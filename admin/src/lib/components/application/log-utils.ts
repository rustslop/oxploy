/**
 * Log parsing and classification utilities.
 * Maps to: dokploy/apps/dokploy/components/dashboard/docker/logs/utils.ts
 */

// ── Types ──────────────────────────────────────────────────────────────

export type LogType = "error" | "warning" | "success" | "info" | "debug";
export type LogVariant = "red" | "yellow" | "green" | "blue" | "orange";
export type TimeFilter = "all" | "1h" | "6h" | "24h" | "168h" | "720h";

export interface LogLine {
	rawTimestamp: string | null;
	timestamp: Date | null;
	message: string;
}

export interface LogStyle {
	type: LogType;
	variant: LogVariant;
	color: string;
}

export interface LogPriorityOption {
	label: string;
	value: string;
}

// ── Constants ──────────────────────────────────────────────────────────

export const LOG_PRIORITIES: LogPriorityOption[] = [
	{ label: "Info", value: "info" },
	{ label: "Success", value: "success" },
	{ label: "Warning", value: "warning" },
	{ label: "Debug", value: "debug" },
	{ label: "Error", value: "error" },
];

const LOG_STYLES: Record<LogType, LogStyle> = {
	error: {
		type: "error",
		variant: "red",
		color: "bg-red-500/40",
	},
	warning: {
		type: "warning",
		variant: "orange",
		color: "bg-orange-500/40",
	},
	debug: {
		type: "debug",
		variant: "yellow",
		color: "bg-yellow-500/40",
	},
	success: {
		type: "success",
		variant: "green",
		color: "bg-green-500/40",
	},
	info: {
		type: "info",
		variant: "blue",
		color: "bg-blue-600/40",
	},
} as const;

export const LINE_COUNT_OPTIONS = [
	{ label: "100 lines", value: 100 },
	{ label: "300 lines", value: 300 },
	{ label: "500 lines", value: 500 },
	{ label: "1000 lines", value: 1000 },
	{ label: "5000 lines", value: 5000 },
] as const;

export const TIME_RANGES: Array<{ label: string; value: TimeFilter }> = [
	{ label: "All time", value: "all" },
	{ label: "Last hour", value: "1h" },
	{ label: "Last 6 hours", value: "6h" },
	{ label: "Last 24 hours", value: "24h" },
	{ label: "Last 7 days", value: "168h" },
	{ label: "Last 30 days", value: "720h" },
] as const;

export const CONTAINER_STATE_COLORS: Record<string, LogVariant> = {
	running: "green",
	ready: "green",
	exited: "red",
	shutdown: "red",
	accepted: "blue",
	created: "blue",
};

// ── Parsing ────────────────────────────────────────────────────────────

export function parseLogs(logString: string): LogLine[] {
	const logRegex =
		/^(?:(?<lineNumber>\d+)\s+)?(?<timestamp>(?:\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z|\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}\.\d{3} UTC))?\s*(?<message>[\s\S]*)$/;

	const results: LogLine[] = [];
	for (const line of logString.split("\n")) {
		const trimmed = line.trim();
		if (trimmed === "") continue;
		const match = trimmed.match(logRegex);
		if (!match) continue;
		const { timestamp, message } = match.groups ?? {};
		if (!message?.trim()) continue;
		results.push({
			rawTimestamp: timestamp ?? null,
			timestamp: timestamp ? new Date(timestamp.replace(" UTC", "Z")) : null,
			message: message.trim(),
		});
	}
	return results;
}

// ── Classification ─────────────────────────────────────────────────────

export function getLogType(message: string): LogStyle {
	// Detect HTTP statusCode
	const statusMatch = message.match(/"statusCode"\s*:\s*"?(\d{3})"?/);

	if (statusMatch) {
		const statusCode = Number(statusMatch[1]);
		if (statusCode >= 500) return LOG_STYLES.error;
		if (statusCode >= 400) return LOG_STYLES.warning;
		if (statusCode >= 200 && statusCode < 300) return LOG_STYLES.success;
		return LOG_STYLES.info;
	}

	const lowerMessage = message.toLowerCase();

	if (
		/(?:^|\s)(?:info|inf|information):?\s/i.test(lowerMessage) ||
		/\[(?:info|information)\]/i.test(lowerMessage) ||
		/\b(?:status|state|current|progress)\b:?\s/i.test(lowerMessage) ||
		/\b(?:processing|executing|performing)\b/i.test(lowerMessage)
	) {
		return LOG_STYLES.info;
	}

	if (
		/(?:^|\s)(?:error|err):?\s/i.test(lowerMessage) ||
		/\b(?:exception|failed|failure)\b/i.test(lowerMessage) ||
		/(?:stack\s?trace):\s*$/i.test(lowerMessage) ||
		/^\s*at\s+[\w.]+\s*\(?.+:\d+:\d+\)?/.test(lowerMessage) ||
		/\b(?:uncaught|unhandled)\s+(?:exception|error)\b/i.test(lowerMessage) ||
		/Error:\s.*(?:in|at)\s+.*:\d+(?::\d+)?/.test(lowerMessage) ||
		/\b(?:errno|code):\s*(?:\d+|[A-Z_]+)\b/i.test(lowerMessage) ||
		/\[(?:error|err|fatal)\]/i.test(lowerMessage) ||
		/\b(?:crash|critical|fatal)\b/i.test(lowerMessage) ||
		/\b(?:fail(?:ed|ure)?|broken|dead)\b/i.test(lowerMessage)
	) {
		return LOG_STYLES.error;
	}

	if (
		/(?:^|\s)(?:warning|warn):?\s/i.test(lowerMessage) ||
		/\[(?:warn(?:ing)?|attention)\]/i.test(lowerMessage) ||
		/(?:deprecated|obsolete)\s+(?:since|in|as\s+of)/i.test(lowerMessage) ||
		/\b(?:caution|attention|notice):\s/i.test(lowerMessage) ||
		/(?:might|may|could)\s+(?:not|cause|lead\s+to)/i.test(lowerMessage) ||
		/(?:!+\s*(?:warning|caution|attention)\s*!+)/i.test(lowerMessage) ||
		/\b(?:deprecated|obsolete)\b/i.test(lowerMessage) ||
		/\b(?:unstable|experimental)\b/i.test(lowerMessage) ||
		/⚠|⚠️/i.test(lowerMessage)
	) {
		return LOG_STYLES.warning;
	}

	if (
		/(?:successfully|complete[d]?)\s+(?:initialized|started|completed|created|done|deployed)/i.test(
			lowerMessage,
		) ||
		/\[(?:success|ok|done)\]/i.test(lowerMessage) ||
		/(?:listening|running)\s+(?:on|at)\s+(?:port\s+)?\d+/i.test(lowerMessage) ||
		/(?:connected|established|ready)\s+(?:to|for|on)/i.test(lowerMessage) ||
		/\b(?:loaded|mounted|initialized)\s+successfully\b/i.test(lowerMessage) ||
		/✓|√|✅|\[ok\]|done!/i.test(lowerMessage) ||
		/\b(?:success(?:ful)?|completed|ready)\b/i.test(lowerMessage) ||
		/\b(?:started|starting|active)\b/i.test(lowerMessage)
	) {
		return LOG_STYLES.success;
	}

	if (
		/(?:^|\s)(?:info|inf):?\s/i.test(lowerMessage) ||
		/\[(info|log|debug|trace|server|db|api|http|request|response)\]/i.test(
			lowerMessage,
		) ||
		/\b(?:version|config|import|load|get|HTTP|PATCH|POST|debug)\b:?/i.test(
			lowerMessage,
		)
	) {
		return LOG_STYLES.debug;
	}

	return LOG_STYLES.info;
}

/**
 * Map a log type value to its badge variant.
 * Used by LogFilters to show colored badge for selected log types.
 */
export function getLogTypeVariant(value: string): LogVariant | "blank" {
	const map: Record<string, LogVariant | "blank"> = {
		success: "green",
		error: "red",
		warning: "orange",
		info: "blue",
		debug: "yellow",
	};
	return map[value] ?? "blank";
}

/**
 * Escape special regex characters in a string.
 */
export function escapeRegExp(str: string): string {
	return str.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}
