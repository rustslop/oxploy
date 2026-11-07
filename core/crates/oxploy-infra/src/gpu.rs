//! NVIDIA GPU detection and passthrough support for Docker containers.
//!
//! Maps to: dokploy/packages/server/src/utils/gpu.ts
//!
//! Provides GPU availability detection, hardware info retrieval, and
//! container device mapping configuration for GPU workloads.
//! Gated behind the `cloud` feature flag.

#![cfg(feature = "cloud")]
#![allow(missing_docs, clippy::missing_errors_doc)]

use std::future::Future;

use serde::{Deserialize, Serialize};

use crate::error::InfraError;
use crate::process::ProcessOutput;

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

/// GPU hardware information.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuInfo {
    /// GPU product name (e.g. "NVIDIA GeForce RTX 4090").
    pub model_name: String,
    /// NVIDIA driver version string.
    pub driver_version: String,
    /// CUDA version string.
    pub cuda_version: String,
    /// Total GPU memory in bytes.
    pub total_memory_bytes: u64,
    /// Number of GPUs detected.
    pub gpu_count: u32,
    /// Whether an NVIDIA GPU is available.
    pub available: bool,
}

// ---------------------------------------------------------------------------
// Functions
// ---------------------------------------------------------------------------

/// Detect whether an NVIDIA GPU is available on the host.
///
/// Checks for the `nvidia-smi` binary in PATH and attempts to run it
/// to confirm the NVIDIA driver is loaded.
///
/// # Errors
///
/// Returns [`InfraError::OperationFailed`] if GPU detection encounters
/// a system error (e.g., cannot execute nvidia-smi).
pub async fn detect_gpu() -> Result<bool, InfraError> {
    let output = tokio::process::Command::new("nvidia-smi")
        .arg("--query-gpu=name")
        .arg("--format=csv,noheader")
        .output()
        .await?;

    // nvidia-smi exits with 0 if GPU is available
    Ok(output.status.success())
}

/// Retrieve detailed GPU hardware information.
///
/// Calls `nvidia-smi` to gather GPU model name, driver version, CUDA
/// version, total memory, and GPU count. Returns a default/empty
/// [`GpuInfo`] if no GPU is detected.
///
/// # Errors
///
/// Returns [`InfraError::OperationFailed`] if `nvidia-smi` cannot be
/// executed or its output cannot be parsed.
pub async fn gpu_info() -> Result<GpuInfo, InfraError> {
    gpu_info_with(&RealNvidiaSmi).await
}

/// One `nvidia-smi` subprocess invocation, abstracted so tests can supply
/// a recording fake instead of spawning real processes.
trait NvidiaSmi {
    /// Run `nvidia-smi` with the given arguments (empty for the bare help
    /// call) and return its captured output.
    fn run(&self, args: &[&str]) -> impl Future<Output = Result<ProcessOutput, InfraError>> + Send;
}

/// Real subprocess runner used by [`gpu_info`].
#[derive(Debug, Default)]
struct RealNvidiaSmi;

impl NvidiaSmi for RealNvidiaSmi {
    async fn run(&self, args: &[&str]) -> Result<ProcessOutput, InfraError> {
        let output = tokio::process::Command::new("nvidia-smi").args(args).output().await?;
        Ok(ProcessOutput {
            exit_code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

/// [`gpu_info`] with the `nvidia-smi` invocation abstracted, so tests can
/// assert exactly which subprocesses are spawned.
async fn gpu_info_with(nvidia_smi: &(impl NvidiaSmi + Sync)) -> Result<GpuInfo, InfraError> {
    // Probe availability: nvidia-smi exits with 0 if a GPU is present
    let probe = nvidia_smi.run(&["--query-gpu=name", "--format=csv,noheader"]).await?;
    if !probe.success() {
        return Ok(GpuInfo {
            model_name: String::new(),
            driver_version: String::new(),
            cuda_version: String::new(),
            total_memory_bytes: 0,
            gpu_count: 0,
            available: false,
        });
    }

    // Query GPU name
    let name_output = nvidia_smi.run(&["--query-gpu=name", "--format=csv,noheader"]).await?;
    let model_name = parse_single_line(name_output.stdout.as_bytes());

    // Query driver version
    let driver_output =
        nvidia_smi.run(&["--query-gpu=driver_version", "--format=csv,noheader"]).await?;
    let driver_version = parse_single_line(driver_output.stdout.as_bytes());

    // nvidia-smi doesn't have a direct CUDA version query, so we parse from the help
    let cuda_version_output = nvidia_smi.run(&[]).await?;
    let cuda_version = parse_cuda_version_from_help(cuda_version_output.stdout.as_bytes());

    // Query total memory
    let mem_output =
        nvidia_smi.run(&["--query-gpu=memory.total", "--format=csv,noheader,nounits"]).await?;
    let total_memory_bytes =
        parse_single_line(mem_output.stdout.as_bytes()).parse::<u64>().unwrap_or(0) * 1_048_576; // Convert MiB to bytes

    // Query GPU count
    let count_output = nvidia_smi.run(&["--query-gpu=count", "--format=csv,noheader"]).await?;
    // count query returns one line per GPU, so the number of lines is the count
    let gpu_count = u32::try_from(count_output.stdout.lines().count()).unwrap_or(u32::MAX);

    Ok(GpuInfo {
        model_name,
        driver_version,
        cuda_version,
        total_memory_bytes,
        gpu_count,
        available: true,
    })
}

/// Set up GPU passthrough for a Docker container config.
///
/// Adds the NVIDIA container runtime and GPU device requests to a
/// container create configuration. The `gpu_count` parameter specifies
/// how many GPUs to allocate (0 = all available).
///
/// Returns the list of additional environment variables and device
/// requests that should be appended to the container config.
///
/// # Arguments
///
/// * `gpu_count` - Number of GPUs to allocate. 0 means all available.
///
/// # Returns
///
/// A tuple of (environment variables, device string) to add to the
/// container configuration.
pub fn setup_gpu_passthrough(gpu_count: u32) -> GpuPassthroughConfig {
    let gpu_env = match gpu_count {
        0 => vec![
            ("NVIDIA_VISIBLE_DEVICES".to_owned(), "all".to_owned()),
            ("NVIDIA_DRIVER_CAPABILITIES".to_owned(), "compute,utility".to_owned()),
        ],
        n => vec![
            ("NVIDIA_VISIBLE_DEVICES".to_owned(), format!("0..{n}")),
            ("NVIDIA_DRIVER_CAPABILITIES".to_owned(), "compute,utility".to_owned()),
        ],
    };

    GpuPassthroughConfig {
        runtime: Some("nvidia".to_owned()),
        environment: gpu_env,
        device_requests: vec![GpuDeviceRequest {
            driver: "nvidia".to_owned(),
            count: if gpu_count == 0 { -1 } else { i64::from(gpu_count) },
            capabilities: vec![vec!["gpu".to_owned()]],
        }],
    }
}

/// Configuration for GPU passthrough on a container.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuPassthroughConfig {
    /// Container runtime to use (typically "nvidia").
    pub runtime: Option<String>,
    /// Environment variables to set on the container.
    pub environment: Vec<(String, String)>,
    /// Device requests for GPU allocation.
    pub device_requests: Vec<GpuDeviceRequest>,
}

/// A GPU device request for Docker container configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuDeviceRequest {
    /// Device driver (e.g. "nvidia").
    pub driver: String,
    /// Number of devices to allocate. -1 means all available.
    pub count: i64,
    /// Required device capabilities.
    pub capabilities: Vec<Vec<String>>,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Parse the first non-empty line from command output.
fn parse_single_line(output: &[u8]) -> String {
    String::from_utf8_lossy(output).lines().next().unwrap_or("").trim().to_owned()
}

/// Parse CUDA version from nvidia-smi help output.
///
/// The help output typically contains a line like:
/// `| NVIDIA-SMI 535.129.03   Driver Version: 535.129.03   CUDA Version: 12.2     |`
fn parse_cuda_version_from_help(output: &[u8]) -> String {
    let text = String::from_utf8_lossy(output);
    for line in text.lines() {
        if let Some(idx) = line.find("CUDA Version:") {
            let after = &line[idx + "CUDA Version:".len()..];
            // The marker is followed by a space before the version; skip it or
            // take_while stops on the separator and yields an empty string.
            let version: String = after
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            return version;
        }
    }
    String::new()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Fake `nvidia-smi` runner: records every argument list it is called
    /// with and answers each known query like a real GPU host would. With
    /// `fail_probe` set, name queries exit non-zero, mimicking nvidia-smi
    /// on a host with no NVIDIA driver.
    #[derive(Debug, Default)]
    struct RecordingNvidiaSmi {
        calls: std::sync::Mutex<Vec<Vec<String>>>,
        fail_probe: bool,
    }

    impl NvidiaSmi for RecordingNvidiaSmi {
        fn run(
            &self,
            args: &[&str],
        ) -> impl Future<Output = Result<ProcessOutput, InfraError>> + Send {
            self.calls
                .lock()
                .expect("calls mutex poisoned")
                .push(args.iter().map(|s| (*s).to_owned()).collect());
            let output = if self.fail_probe && args.contains(&"--query-gpu=name") {
                ProcessOutput {
                    exit_code: 1,
                    stdout: String::new(),
                    stderr: "No devices were found\n".to_owned(),
                }
            } else {
                let stdout = if args.is_empty() {
                    "| NVIDIA-SMI 550.54.14   Driver Version: 550.54.14   CUDA Version: 12.4     |\n"
                        .to_owned()
                } else if args.contains(&"--query-gpu=name") {
                    "Fake RTX 4090\n".to_owned()
                } else if args.contains(&"--query-gpu=driver_version") {
                    "550.54.14\n".to_owned()
                } else if args.contains(&"--query-gpu=memory.total") {
                    "24564\n".to_owned()
                } else if args.contains(&"--query-gpu=count") {
                    "1\n".to_owned()
                } else {
                    format!("UNEXPECTED_QUERY {args:?}\n")
                };
                ProcessOutput { exit_code: 0, stdout, stderr: String::new() }
            };
            std::future::ready(Ok(output))
        }
    }

    impl RecordingNvidiaSmi {
        fn recorded_calls(&self) -> Vec<Vec<String>> {
            self.calls.lock().expect("calls mutex poisoned").clone()
        }
    }

    #[tokio::test]
    async fn test_gpu_info_spawns_each_nvidia_smi_query_once() {
        let runner = RecordingNvidiaSmi::default();

        let info =
            gpu_info_with(&runner).await.expect("gpu_info should succeed on a fake GPU host");

        assert_eq!(info.model_name, "Fake RTX 4090");
        assert_eq!(info.driver_version, "550.54.14");
        assert_eq!(info.cuda_version, "12.4");
        assert_eq!(info.total_memory_bytes, 24564 * 1_048_576);
        assert_eq!(info.gpu_count, 1);
        assert!(info.available);

        // Each piece of information costs exactly one nvidia-smi subprocess:
        // availability probe, name, driver, bare help call for CUDA, memory,
        // count. A duplicated query means a wasted subprocess per gpu_info()
        // call on every GPU host.
        let expected: Vec<Vec<&str>> = vec![
            vec!["--query-gpu=name", "--format=csv,noheader"],
            vec!["--query-gpu=name", "--format=csv,noheader"],
            vec!["--query-gpu=driver_version", "--format=csv,noheader"],
            vec![],
            vec!["--query-gpu=memory.total", "--format=csv,noheader,nounits"],
            vec!["--query-gpu=count", "--format=csv,noheader"],
        ];
        assert_eq!(
            runner.recorded_calls(),
            expected,
            "each nvidia-smi query must be spawned exactly once"
        );
    }

    #[tokio::test]
    async fn test_gpu_info_reports_absent_gpu_when_probe_fails() {
        let runner = RecordingNvidiaSmi { fail_probe: true, ..Default::default() };

        let info = gpu_info_with(&runner)
            .await
            .expect("gpu_info should succeed when nvidia-smi reports no GPU");

        assert_eq!(
            info,
            GpuInfo {
                model_name: String::new(),
                driver_version: String::new(),
                cuda_version: String::new(),
                total_memory_bytes: 0,
                gpu_count: 0,
                available: false,
            }
        );
        // The failing probe must short-circuit: no further queries.
        assert_eq!(
            runner.recorded_calls().len(),
            1,
            "a failed availability probe must not spawn further nvidia-smi calls"
        );
    }

    #[test]
    fn test_parse_single_line() {
        let output = b"RTX 4090\n";
        assert_eq!(parse_single_line(output), "RTX 4090");
    }

    #[test]
    fn test_parse_single_line_empty() {
        let output = b"";
        assert_eq!(parse_single_line(output), "");
    }

    #[test]
    fn test_parse_single_line_multiline() {
        let output = b"line1\nline2\nline3\n";
        assert_eq!(parse_single_line(output), "line1");
    }

    #[test]
    fn test_parse_cuda_version_from_help() {
        let output =
            b"| NVIDIA-SMI 535.129.03   Driver Version: 535.129.03   CUDA Version: 12.2     |\n";
        assert_eq!(parse_cuda_version_from_help(output), "12.2");
    }

    #[test]
    fn test_parse_cuda_version_not_found() {
        let output = b"no cuda version here\n";
        assert_eq!(parse_cuda_version_from_help(output), "");
    }

    #[test]
    fn test_gpu_passthrough_all_gpus() {
        let config = setup_gpu_passthrough(0);
        assert_eq!(config.runtime.as_deref(), Some("nvidia"));
        assert_eq!(config.device_requests.len(), 1);
        assert_eq!(config.device_requests[0].count, -1);
        assert_eq!(
            config
                .environment
                .iter()
                .find(|(k, _)| k == "NVIDIA_VISIBLE_DEVICES")
                .map(|(_, v)| v.as_str()),
            Some("all")
        );
    }

    #[test]
    fn test_gpu_passthrough_specific_count() {
        let config = setup_gpu_passthrough(2);
        assert_eq!(config.device_requests[0].count, 2);
        assert_eq!(
            config
                .environment
                .iter()
                .find(|(k, _)| k == "NVIDIA_VISIBLE_DEVICES")
                .map(|(_, v)| v.as_str()),
            Some("0..2")
        );
    }

    #[test]
    fn test_gpu_passthrough_single_gpu() {
        let config = setup_gpu_passthrough(1);
        assert_eq!(config.device_requests[0].count, 1);
        assert_eq!(
            config
                .environment
                .iter()
                .find(|(k, _)| k == "NVIDIA_VISIBLE_DEVICES")
                .map(|(_, v)| v.as_str()),
            Some("0..1")
        );
    }
}
