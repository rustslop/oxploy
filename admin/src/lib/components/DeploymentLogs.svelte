<script lang="ts">
	import { onMount } from "svelte";
	import { Button } from "$lib/components/ui/button";

	let { deploymentId }: { deploymentId: string } = $props();

	let logs = $state<string[]>([]);
	let status = $state<"connecting" | "connected" | "disconnected">("connecting");
	let ws: WebSocket | null = $state(null);
	let logContainer: HTMLDivElement | undefined = $state();
	let autoScroll = $state(true);

	function connect() {
		if (ws && (ws.readyState === WebSocket.CONNECTING || ws.readyState === WebSocket.OPEN)) {
			return;
		}

		status = "connecting";
		const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
		const url = `${protocol}//${window.location.host}/ws/listen-deployment/${deploymentId}`;
		ws = new WebSocket(url);

		ws.onopen = () => {
			status = "connected";
		};

		ws.onmessage = (event) => {
			logs = [...logs, event.data];
			if (autoScroll) {
				requestAnimationFrame(() => {
					if (logContainer) logContainer.scrollTop = logContainer.scrollHeight;
				});
			}
		};

		ws.onclose = () => {
			status = "disconnected";
		};

		ws.onerror = () => {
			status = "disconnected";
		};
	}

	function clearLogs() {
		logs = [];
	}

	function handleScroll() {
		if (!logContainer) return;
		const atBottom =
			logContainer.scrollHeight - logContainer.scrollTop - logContainer.clientHeight < 40;
		autoScroll = atBottom;
	}

	onMount(() => {
		connect();
		return () => {
			ws?.close();
		};
	});
</script>

<div class="rounded-lg border bg-zinc-950 text-zinc-100 overflow-hidden">
	<!-- Header bar -->
	<div class="flex items-center justify-between px-3 py-2 border-b border-zinc-800 bg-zinc-900">
		<div class="flex items-center gap-2 text-xs text-zinc-400">
			<span
				class="size-2 rounded-full {status === 'connected'
					? 'bg-green-500'
					: status === 'connecting'
						? 'bg-yellow-500 animate-pulse'
						: 'bg-red-500'}"
			></span>
			<span class="capitalize">{status}</span>
		</div>
		<div class="flex items-center gap-2">
			<Button
				variant="ghost"
				class="h-auto px-1.5 py-0.5 text-xs text-zinc-400 hover:bg-transparent hover:text-zinc-200 dark:hover:bg-transparent"
				onclick={clearLogs}
			>
				Clear
			</Button>
			{#if status === "disconnected"}
				<Button
					variant="ghost"
					class="h-auto px-1.5 py-0.5 text-xs text-zinc-400 hover:bg-transparent hover:text-zinc-200 dark:hover:bg-transparent"
					onclick={connect}
				>
					Reconnect
				</Button>
			{/if}
		</div>
	</div>

	<!-- Log output area -->
	<div
		bind:this={logContainer}
		onscroll={handleScroll}
		class="p-3 font-mono text-xs overflow-y-auto max-h-[500px] space-y-0.5"
	>
		{#if logs.length === 0}
			<div class="text-zinc-500 italic">
				{status === "connecting" ? "Connecting to deployment stream..." : "Waiting for logs..."}
			</div>
		{:else}
			{#each logs as line, i}
				<div class="whitespace-pre-wrap break-all leading-relaxed">{line}</div>
			{/each}
			{#if !autoScroll}
				<Button
					variant="secondary"
					onclick={() => {
						autoScroll = true;
						requestAnimationFrame(() => {
							if (logContainer) logContainer.scrollTop = logContainer.scrollHeight;
						});
					}}
					class="fixed bottom-4 right-4 h-auto rounded-full bg-zinc-800 border border-zinc-700 px-3 py-1.5 text-xs text-zinc-300 hover:text-zinc-100 hover:bg-zinc-700 dark:hover:bg-zinc-700 shadow-lg"
				>
					Scroll to bottom
				</Button>
			{/if}
		{/if}
	</div>
</div>
