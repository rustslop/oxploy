//! The check log: one `PASS`, `FAIL`, `BUG` or `FIXED` line per check.

use std::fmt::{Display, Write};

use crate::Failure;
use crate::report::Out;

/// What a check for a known bug saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bug {
    /// The product did what the bug breaks, and the bug showed.
    Present,
    /// The product did what the bug breaks, and the bug did not show.
    Gone,
    /// The product never did what the bug breaks, so whether the bug is
    /// there is not known. Why it did not is here, for the line.
    Inconclusive(String),
}

/// Every check of one scenario, with the lines it printed.
#[derive(Debug)]
pub struct Checks {
    out: Out,
    passed: usize,
    failed: Vec<String>,
    known_bugs: usize,
    fixed: usize,
}

impl Checks {
    /// A log that writes to `out`.
    #[must_use]
    pub fn new(out: Out) -> Self {
        Self { out, passed: 0, failed: Vec::new(), known_bugs: 0, fixed: 0 }
    }

    /// Print a heading, as the smoke script did: `== Install`.
    pub fn section(&self, title: &str) {
        self.out.line(format!("== {title}"));
    }

    /// Record a pass.
    pub fn pass(&mut self, label: &str) {
        self.out.line(format!("PASS   {label}"));
        self.passed += 1;
    }

    /// Record a failure and go on: one failed check must not hide the others.
    pub fn fail(&mut self, label: &str, detail: impl AsRef<str>) {
        self.out.line(format!("FAIL   {label}: {}", detail.as_ref()));
        self.failed.push(label.to_owned());
    }

    /// Record `actual == expected` as a pass, anything else as a failure.
    pub fn eq<T: PartialEq + Display + ?Sized>(&mut self, label: &str, actual: &T, expected: &T) {
        if actual == expected {
            self.pass(label);
        } else {
            self.fail(label, format!("expected '{expected}', got '{actual}'"));
        }
    }

    /// Record `ok` as a pass, with `detail` saying what went wrong when it is not.
    pub fn is(&mut self, label: &str, ok: bool, detail: impl FnOnce() -> String) {
        if ok {
            self.pass(label);
        } else {
            self.fail(label, detail());
        }
    }

    /// A product bug that another plan step fixes. It is reported and never
    /// counted as a failure, so a run can pass while the bug is still there.
    /// When the bug is gone the line says so: `fixed_name` is the check it
    /// should become. When the check could not judge, because the product
    /// never did what the bug would have shown in, it fails under that name
    /// and the line says why: a bug nobody saw is not a bug that is gone.
    pub fn known_bug(
        &mut self,
        bug: impl FnOnce() -> String,
        step: &'static str,
        seen: Bug,
        fixed_name: &str,
    ) {
        match seen {
            Bug::Present => {
                self.out.line(format!("BUG    {} -> {step}", bug()));
                self.known_bugs += 1;
            }
            Bug::Gone => {
                self.out.line(format!(
                    "FIXED  {fixed_name}: remove the workaround and update docs ({step})"
                ));
                self.fixed += 1;
            }
            Bug::Inconclusive(why) => {
                self.fail(fixed_name, format!("{} ({step}) was not judged: {why}", bug()));
            }
        }
    }

    /// Stop the scenario here. `reason` is printed after `ABORT`, so a failed
    /// run says what was missing.
    pub fn abort(&self, reason: impl AsRef<str>) -> Failure {
        self.out.line(format!("ABORT  {}.", reason.as_ref()));
        Failure::new(reason.as_ref())
    }

    /// A prerequisite the scenario cannot go on without: `Ok` with the value,
    /// or `Err`, because carrying on would report false results.
    pub fn need<T>(&self, label: &str, value: Option<T>) -> Result<T, Failure> {
        if let Some(value) = value {
            return Ok(value);
        }
        Err(self.abort(format!("{label} is empty")))
    }

    /// The labels of the failed checks.
    #[must_use]
    pub fn failed(&self) -> &[String] {
        &self.failed
    }

    /// The counts of one run, in words.
    #[must_use]
    pub fn summary(&self) -> String {
        let mut summary = format!(
            "{} passed, {} failed, {} known bugs",
            self.passed,
            self.failed.len(),
            self.known_bugs
        );
        if self.fixed > 0 {
            // Writing into a String cannot fail.
            let _ = write!(summary, ", {} no longer present", self.fixed);
        }
        summary
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex, PoisonError};

    fn text(written: &Arc<Mutex<Vec<u8>>>) -> String {
        String::from_utf8(written.lock().unwrap_or_else(PoisonError::into_inner).clone()).unwrap()
    }

    #[test]
    fn eq_prints_pass_or_fail_and_remembers_the_failures() {
        let (out, written) = Out::buffer();
        let mut checks = Checks::new(out);
        checks.eq("admin setup", &200_u16, &200);
        checks.eq("service reaches 1 replica", "0/1", "1/1");
        assert_eq!(
            text(&written),
            "PASS   admin setup\nFAIL   service reaches 1 replica: expected '1/1', got '0/1'\n"
        );
        assert_eq!(checks.failed(), ["service reaches 1 replica"]);
        assert_eq!(checks.summary(), "1 passed, 1 failed, 0 known bugs");
    }

    #[test]
    fn is_prints_pass_or_a_fail_with_its_detail() {
        let (out, written) = Out::buffer();
        let mut checks = Checks::new(out);
        checks.is("no failed requests during a redeploy", true, || String::from("unused"));
        checks.is("start restores service", false, || String::from("status 502"));
        assert_eq!(
            text(&written),
            "PASS   no failed requests during a redeploy\nFAIL   start restores service: status 502\n"
        );
        assert_eq!(checks.summary(), "1 passed, 1 failed, 0 known bugs");
    }

    #[test]
    fn a_known_bug_is_reported_and_never_fails_the_run() {
        let (out, written) = Out::buffer();
        let mut checks = Checks::new(out);
        checks.known_bug(
            || String::from("CPU and memory limits are never applied"),
            "P04.S01",
            Bug::Present,
            "resource limits",
        );
        assert_eq!(text(&written), "BUG    CPU and memory limits are never applied -> P04.S01\n");
        assert_eq!(checks.failed(), Vec::<String>::new());
        assert_eq!(checks.summary(), "0 passed, 0 failed, 1 known bugs");
    }

    #[test]
    fn a_known_bug_that_is_gone_says_so() {
        let (out, written) = Out::buffer();
        let mut checks = Checks::new(out);
        checks.known_bug(|| String::from("unused"), "P16.S01", Bug::Gone, "OpenAPI");
        assert_eq!(
            text(&written),
            "FIXED  OpenAPI: remove the workaround and update docs (P16.S01)\n"
        );
        assert_eq!(checks.failed(), Vec::<String>::new());
        assert_eq!(checks.summary(), "0 passed, 0 failed, 0 known bugs, 1 no longer present");
    }

    #[test]
    fn a_known_bug_nobody_could_have_seen_fails_the_check_and_is_not_counted_as_gone() {
        let (out, written) = Out::buffer();
        let mut checks = Checks::new(out);
        checks.known_bug(
            || String::from("a crash-looping container reports deployment 'done'"),
            "P04.S03",
            Bug::Inconclusive(String::from(
                "the server did not accept the deploy: 403 Forbidden {\"title\":\"Forbidden\"}",
            )),
            "failed deploy detection",
        );
        assert_eq!(
            text(&written),
            "FAIL   failed deploy detection: a crash-looping container reports deployment 'done' \
             (P04.S03) was not judged: the server did not accept the deploy: 403 Forbidden \
             {\"title\":\"Forbidden\"}\n"
        );
        assert_eq!(checks.failed(), ["failed deploy detection"]);
        // It is a failure like any other, and nothing says a bug is gone.
        assert_eq!(checks.summary(), "0 passed, 1 failed, 0 known bugs");

        checks.known_bug(|| String::from("unused"), "P16.S01", Bug::Present, "OpenAPI");
        checks.known_bug(|| String::from("unused"), "P04.S01", Bug::Gone, "resource limits");
        assert_eq!(checks.summary(), "0 passed, 1 failed, 1 known bugs, 1 no longer present");
    }

    #[test]
    fn a_section_prints_its_title_as_a_heading() {
        let (out, written) = Out::buffer();
        let mut checks = Checks::new(out);
        checks.section("Database, backup and restore");
        checks.pass("S3 destination test");
        assert_eq!(text(&written), "== Database, backup and restore\nPASS   S3 destination test\n");
    }

    #[test]
    fn need_stops_the_scenario_when_a_prerequisite_is_missing() {
        let (out, written) = Out::buffer();
        let checks = Checks::new(out);
        let present = checks.need("project id", Some("p1".to_owned())).unwrap();
        assert_eq!(present, "p1");
        let missing = checks.need::<String>("login cookie", None).unwrap_err();
        assert_eq!(missing.message, "login cookie is empty");
        assert_eq!(text(&written), "ABORT  login cookie is empty.\n");
    }
}
