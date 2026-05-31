/**
 * Maps to: dokploy/apps/dokploy/lib/utils.ts (formatTimestamp)
 * Shared types and utilities for chart components.
 */

// ── Time-series data point (free-tier Docker stats) ──────────────────────

export interface CpuDataPoint {
	/** ISO timestamp */
	time: string;
	/** CPU usage value string like "45.2%" */
	value: string;
}

export interface MemoryDataPoint {
	time: string;
	value: {
		used: number;
		total: number;
	};
}

export interface NetworkDataPoint {
	time: string;
	value: {
		inputMb: number;
		outputMb: number;
	};
}

export interface BlockDataPoint {
	time: string;
	value: {
		readMb: number;
		writeMb: number;
	};
}

export interface DiskDataPoint {
	time: string;
	value: {
		diskTotal: number;
		diskUsage: number;
		diskUsedPercentage: number;
		diskFree: number;
	};
}

// ── Paid-tier metric types (server monitoring) ───────────────────────────

export interface CpuMetric {
	timestamp: string;
	cpu: number;
}

export interface MemoryMetric {
	timestamp: string;
	memUsed: number;
	memUsedGB: number;
	memTotal: string;
}

export interface NetworkMetric {
	timestamp: string;
	networkIn: number;
	networkOut: number;
}

export interface DiskMetric {
	timestamp: string;
	diskUsed: number;
	diskTotal: string;
}

export interface BlockIOMetric {
	timestamp: string;
	read: number;
	write: number;
	readUnit: string;
	writeUnit: string;
}

// ── Aggregated Docker stats (from WebSocket) ─────────────────────────────

export interface DockerStats {
	cpu: CpuDataPoint;
	memory: MemoryDataPoint;
	block: BlockDataPoint;
	network: NetworkDataPoint;
	disk: DiskDataPoint;
}

export type DockerStatsJSON = {
	cpu: CpuDataPoint[];
	memory: MemoryDataPoint[];
	block: BlockDataPoint[];
	network: NetworkDataPoint[];
	disk: DiskDataPoint[];
};

// ── Chart color tokens (CSS custom properties matching Dokploy theme) ────

export const CHART_COLORS = {
	/** hsl(var(--chart-1)) — primary blue */
	chart1: "hsl(var(--chart-1))",
	/** hsl(var(--chart-2)) — green */
	chart2: "hsl(var(--chart-2))",
	/** hsl(var(--chart-3)) — amber/orange */
	chart3: "hsl(var(--chart-3))",
	/** hsl(var(--chart-4)) — purple */
	chart4: "hsl(var(--chart-4))",
	/** hsl(var(--chart-5)) — rose */
	chart5: "hsl(var(--chart-5))",
} as const;

// ── Helpers ──────────────────────────────────────────────────────────────

/**
 * Convert memory string (e.g. "1.5GiB") to bytes.
 * Maps to: dokploy show-free-container-monitoring.tsx convertMemoryToBytes
 */
export function convertMemoryToBytes(memoryString: string | undefined): number {
	if (!memoryString || typeof memoryString !== "string") {
		return 0;
	}

	const value = Number.parseFloat(memoryString) || 0;
	const unit = memoryString.replace(/[0-9.]/g, "").trim();

	switch (unit) {
		case "KiB":
			return value * 1024;
		case "MiB":
			return value * 1024 * 1024;
		case "GiB":
			return value * 1024 * 1024 * 1024;
		case "TiB":
			return value * 1024 * 1024 * 1024 * 1024;
		default:
			return value;
	}
}

/**
 * Format bytes into human-readable size.
 */
export function formatSize(bytes: number): string {
	if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(2)} GB`;
	if (bytes >= 1024 ** 2) return `${(bytes / 1024 ** 2).toFixed(1)} MB`;
	if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
	return `${bytes} B`;
}

/**
 * Format an ISO timestamp into a locale string.
 * Maps to: dokploy lib/utils.ts formatTimestamp
 */
export function formatTimestamp(timestamp: string | number): string {
	try {
		if (typeof timestamp === "string" && timestamp.includes("T")) {
			const date = new Date(timestamp);
			if (!Number.isNaN(date.getTime())) {
				return date.toLocaleString();
			}
		}
		return "Invalid date";
	} catch {
		return "Invalid date";
	}
}

/**
 * Format a memory value with locale-aware formatting.
 */
export function formatMemoryValue(value: number): string {
	return value.toLocaleString("en-US", {
		minimumFractionDigits: 1,
		maximumFractionDigits: 2,
	});
}
