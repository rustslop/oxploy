import { useQuery } from "$lib/api/use-query.svelte";
import { apiFetch } from "$lib/api/client";

export interface ContainerMetrics {
	container_id: string;
	name: string;
	cpu_percent: number;
	memory_bytes: number;
	memory_limit_bytes: number;
	network_rx_bytes: number;
	network_tx_bytes: number;
}

export interface HostMetrics {
	cpu_percent: number;
	memory_total_bytes: number;
	memory_used_bytes: number;
	disk_total_bytes: number;
	disk_used_bytes: number;
	uptime_secs: number;
}

export function useContainerMetrics() {
	return useQuery<ContainerMetrics[]>(
		() => apiFetch<ContainerMetrics[]>("/monitoring/containers"),
		30000,
	);
}

export function useHostMetrics() {
	return useQuery<HostMetrics>(
		() => apiFetch<HostMetrics>("/monitoring/host"),
		30000,
	);
}
