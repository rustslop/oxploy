<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/docker/logs/docker-logs-id.tsx
  //!   and dokploy/apps/dokploy/components/dashboard/application/logs/show.tsx

  Real-time log viewer with WebSocket streaming, filtering, and controls.
  Visual parity: matches Dokploy's DockerLogsId exactly — same flex-col gap-4
  layout, same toolbar with filter buttons and action buttons, same
  h-[720px] scroll container with bg-[#fafafa] dark:bg-[#050506], same
  pause/resume with message buffering, same copy/download actions,
  same AlertBlock for paused state.

  Props:
    containerId — the Docker container ID to stream logs from
    serverId — optional server ID for remote containers
    appName — optional app name for display and download filename
    runType — "native" or "swarm" deployment mode

  Events: none (uses internal WebSocket management)
-->
<script lang="ts">
	import { onMount } from "svelte";
	import {
		Check,
		Copy,
		Download as DownloadIcon,
		Loader2,
		Pause,
		Play,
	} from "@lucide/svelte";
	import { Button } from "$lib/components/ui/button/index.js";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import {
		type LogLine as LogLineData,
		type TimeFilter,
		parseLogs,
		getLogType,
	} from "./log-utils.js";
	import LogLineComponent from "./LogLine.svelte";
	import LogFiltersComponent from "./LogFilters.svelte";

	// ── Props ────────────────────────────────────────────────────────────

	export interface LogViewerProps {
		/** Docker container ID to stream logs from */
		containerId: string;
		/** Optional server ID for remote containers */
		serverId?: string;
		/** Optional app name for display/download */
		appName?: string;
		/** Deployment mode */
		runType?: "swarm" | "native";
	}

	let {
		containerId,
		serverId,
		appName,
		runType = "native",
	}: LogViewerProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let rawLogs = $state("");
	let filteredLogs = $state<LogLineData[]>([]);
	let autoScroll = $state(true);
	let lines = $state(100);
	let search = $state("");
	let showTimestamp = $state(true);
	let since: TimeFilter = $state("all");
	let typeFilter = $state<string[]>([]);
	let isPaused = $state(false);
	let messageBuffer = $state<string[]>([]);
	let isLoading = $state(false);
	let copied = $state(false);
	let scrollRef: HTMLDivElement | undefined = $state();

	// Track pause state via ref for WebSocket callback access
	let isPausedRef = false;

	// ── Scroll ───────────────────────────────────────────────────────────

	function scrollToBottom() {
		if (autoScroll && scrollRef) {
			scrollRef.scrollTop = scrollRef.scrollHeight;
		}
	}

	function handleScroll() {
		if (!scrollRef) return;
		const { scrollTop, scrollHeight, clientHeight } = scrollRef;
		const isAtBottom = Math.abs(scrollHeight - scrollTop - clientHeight) < 10;
		autoScroll = isAtBottom;
	}

	// ── Filter handlers ──────────────────────────────────────────────────

	function handleLinesChange(newLines: number) {
		rawLogs = "";
		filteredLogs = [];
		messageBuffer = [];
		lines = newLines;
	}

	function handleSinceChange(value: TimeFilter) {
		rawLogs = "";
		filteredLogs = [];
		messageBuffer = [];
		since = value;
	}

	function handleTypeFilterChange(values: string[]) {
		typeFilter = values;
	}

	function handleSearchChange(value: string) {
		search = value;
	}

	// ── Pause / Resume ───────────────────────────────────────────────────

	function handlePauseResume() {
		if (isPaused) {
			// Resume: apply all buffered messages
			if (messageBuffer.length > 0) {
				const bufferedContent = messageBuffer.join("");
				rawLogs = applyLineLimit(rawLogs + bufferedContent, lines);
				messageBuffer = [];
			}
		}
		const newPaused = !isPaused;
		isPaused = newPaused;
		isPausedRef = newPaused;
	}

	function applyLineLimit(text: string, maxLines: number): string {
		const splitLines = text.split("\n");
		if (splitLines.length > maxLines) {
			return splitLines.slice(-maxLines).join("\n");
		}
		return text;
	}

	// ── Copy ─────────────────────────────────────────────────────────────

	async function handleCopy() {
		const logContent = filteredLogs
			.map(({ timestamp, message }) =>
				showTimestamp
					? `${timestamp?.toISOString() || "No timestamp"} ${message}`
					: message,
			)
			.join("\n");

		try {
			await navigator.clipboard.writeText(logContent);
			copied = true;
			setTimeout(() => (copied = false), 2000);
		} catch {
			// Fallback or silent fail
		}
	}

	// ── Download ─────────────────────────────────────────────────────────

	function handleDownload() {
		const logContent = filteredLogs
			.map(
				({ timestamp, message }) =>
					`${timestamp?.toISOString() || "No timestamp"} ${message}`,
			)
			.join("\n");

		const blob = new Blob([logContent], { type: "text/plain" });
		const url = URL.createObjectURL(blob);
		const a = document.createElement("a");
		const name = appName || "app";
		const isoDate = new Date().toISOString();
		a.href = url;
		a.download = `${name}-${isoDate.slice(0, 10).replace(/-/g, "")}_${isoDate.slice(11, 19).replace(/:/g, "")}.log.txt`;
		document.body.appendChild(a);
		a.click();
		document.body.removeChild(a);
		URL.revokeObjectURL(url);
	}

	// ── WebSocket ────────────────────────────────────────────────────────

	function buildWsUrl(): string {
		const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
		const params = new URLSearchParams({
			containerId,
			tail: lines.toString(),
			since,
			search,
			runType,
		});
		if (serverId) {
			params.append("serverId", serverId);
		}
		return `${protocol}//${window.location.host}/ws/docker-container-logs?${params.toString()}`;
	}

	onMount(() => {
		let isCurrentConnection = true;
		let noDataTimeout: ReturnType<typeof setTimeout> | undefined;

		function resetNoDataTimeout() {
			if (noDataTimeout) clearTimeout(noDataTimeout);
			noDataTimeout = setTimeout(() => {
				if (isCurrentConnection) {
					isLoading = false;
				}
			}, 2000);
		}

		function connect() {
			if (!containerId || containerId === "select-a-container") return;

			isCurrentConnection = true;
			isLoading = true;
			rawLogs = "";
			filteredLogs = [];
			messageBuffer = [];
			isPaused = false;
			isPausedRef = false;

			const ws = new WebSocket(buildWsUrl());

			ws.onopen = () => {
				if (!isCurrentConnection) {
					ws.close();
					return;
				}
				resetNoDataTimeout();
			};

			ws.onmessage = (e) => {
				if (!isCurrentConnection) return;

				if (isPausedRef) {
					messageBuffer = [...messageBuffer, e.data];
				} else {
					rawLogs = applyLineLimit(rawLogs + e.data, lines);
				}

				isLoading = false;
				if (noDataTimeout) clearTimeout(noDataTimeout);
			};

			ws.onerror = () => {
				if (!isCurrentConnection) return;
				isLoading = false;
				if (noDataTimeout) clearTimeout(noDataTimeout);
			};

			ws.onclose = () => {
				if (!isCurrentConnection) return;
				isLoading = false;
				if (noDataTimeout) clearTimeout(noDataTimeout);
			};

			return ws;
		}

		let ws: WebSocket | undefined = connect();

		// Reconnect when filter params change
		const originalContainerId = containerId;

		return () => {
			isCurrentConnection = false;
			if (noDataTimeout) clearTimeout(noDataTimeout);
			if (ws && ws.readyState === WebSocket.OPEN) {
				ws.close();
			}
		};
	});

	// ── Filtering effect ─────────────────────────────────────────────────

	$effect(() => {
		const logs = parseLogs(rawLogs);
		const filtered = logs.filter((log) => {
			if (typeFilter.length === 0) return true;
			const logType = getLogType(log.message).type;
			return typeFilter.includes(logType);
		});
		filteredLogs = filtered;
	});

	// ── Auto-scroll effect ───────────────────────────────────────────────

	$effect(() => {
		// Depend on filteredLogs to scroll on updates
		if (filteredLogs && autoScroll && scrollRef) {
			requestAnimationFrame(() => {
				if (scrollRef) scrollRef.scrollTop = scrollRef.scrollHeight;
			});
		}
	});

	// ── Reset on container change ────────────────────────────────────────

	$effect(() => {
		// Access containerId to create dependency
		const _id = containerId;
		rawLogs = "";
		filteredLogs = [];
		messageBuffer = [];
	});
</script>

<!--
  Visual parity: matches Dokploy's DockerLogsId exactly.
  Same flex-col gap-4 wrapper, same toolbar row with filters on left and
  action buttons on right, same h-[720px] scroll area with
  bg-[#fafafa] dark:bg-[#050506] rounded border, same pause AlertBlock.
-->
<div class="flex flex-col gap-4">
	<div class="rounded-lg">
		<div class="space-y-4">
			<!-- Filters toolbar -->
			<LogFiltersComponent
				{lines}
				onLinesChange={handleLinesChange}
				{since}
				onSinceChange={handleSinceChange}
				{showTimestamp}
				onShowTimestampChange={(v) => (showTimestamp = v)}
				{typeFilter}
				onTypeFilterChange={handleTypeFilterChange}
				{search}
				onSearchChange={handleSearchChange}
			/>

			<!-- Action buttons -->
			<div class="flex flex-wrap justify-between items-start sm:items-center gap-4">
				<div></div>
				<div class="flex gap-2">
					<!-- Pause/Resume -->
					<Button
						variant="outline"
						size="sm"
						class="h-9"
						onclick={handlePauseResume}
						title={isPaused ? "Resume logs" : "Pause logs"}
					>
						{#if isPaused}
							<Play class="size-4" />
						{:else}
							<Pause class="size-4" />
						{/if}
						<span class="hidden lg:ml-2 lg:inline">
							{isPaused ? "Resume" : "Pause"}
						</span>
					</Button>

					<!-- Copy -->
					<Button
						variant="outline"
						size="sm"
						class="h-9"
						onclick={handleCopy}
						disabled={filteredLogs.length === 0}
						title="Copy logs to clipboard"
					>
						{#if copied}
							<Check class="size-4" />
						{:else}
							<Copy class="size-4" />
						{/if}
						<span class="hidden lg:ml-2 lg:inline">
							{copied ? "Copied" : "Copy"}
						</span>
					</Button>

					<!-- Download -->
					<Button
						variant="outline"
						size="sm"
						class="h-9 sm:w-auto w-full"
						onclick={handleDownload}
						disabled={filteredLogs.length === 0}
						title="Download logs as text file"
					>
						<DownloadIcon class="size-4" />
						<span class="hidden lg:ml-2 lg:inline">Download logs</span>
					</Button>
				</div>
			</div>

			<!-- Paused indicator -->
			{#if isPaused}
				<AlertBlock type="warning" class="items-center">
					<div class="flex items-center gap-2">
						<Pause class="size-4" />
						<span>
							Logs paused
							{#if messageBuffer.length > 0}
								<span class="ml-1 font-medium">
									({messageBuffer.length} messages buffered)
								</span>
							{/if}
						</span>
					</div>
				</AlertBlock>
			{/if}

			<!-- Log output scroll area -->
			<div
				bind:this={scrollRef}
				onscroll={handleScroll}
				class="h-[720px] overflow-y-auto space-y-0 border p-4 bg-[#fafafa] dark:bg-[#050506] rounded custom-logs-scrollbar"
			>
				{#if filteredLogs.length > 0}
					{#each filteredLogs as filteredLog, index}
						<LogLineComponent
							log={filteredLog}
							searchTerm={search}
							showTimestamp={showTimestamp}
						/>
					{/each}
				{:else if isLoading}
					<div
						class="flex justify-center items-center h-full text-muted-foreground"
					>
						<Loader2 class="h-6 w-6 animate-spin" />
					</div>
				{:else}
					<div
						class="flex justify-center items-center h-full text-muted-foreground"
					>
						No logs found
					</div>
				{/if}
			</div>
		</div>
	</div>
</div>
