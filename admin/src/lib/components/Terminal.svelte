<script lang="ts">
	import { onMount } from "svelte";
	import { Terminal as XTerm } from "@xterm/xterm";
	import { FitAddon } from "@xterm/addon-fit";
	import { WebLinksAddon } from "@xterm/addon-web-links";
	import "@xterm/xterm/css/xterm.css";
	import { Button } from "$lib/components/ui/button";

	let {
		wsUrl,
		cols = 80,
		rows = 24,
	}: {
		wsUrl: string;
		cols?: number;
		rows?: number;
	} = $props();

	let container: HTMLDivElement | undefined = $state();
	let status = $state<"connecting" | "connected" | "disconnected">("connecting");
	let term: XTerm | null = null;
	let fitAddon: FitAddon | null = null;
	let ws: WebSocket | null = null;
	let resizeObserver: ResizeObserver | null = null;

	function connect() {
		if (ws && (ws.readyState === WebSocket.CONNECTING || ws.readyState === WebSocket.OPEN)) {
			return;
		}

		status = "connecting";
		ws = new WebSocket(wsUrl);
		ws.binaryType = "arraybuffer";

		ws.onopen = () => {
			status = "connected";
			sendResize();
		};

		ws.onmessage = (event) => {
			if (!term) return;
			if (event.data instanceof ArrayBuffer) {
				term.write(new Uint8Array(event.data));
			} else {
				term.write(event.data);
			}
		};

		ws.onclose = () => {
			status = "disconnected";
			if (term) {
				term.write("\r\n\x1b[31m--- Disconnected ---\x1b[0m\r\n");
			}
		};

		ws.onerror = () => {
			status = "disconnected";
		};
	}

	function sendResize() {
		if (!ws || ws.readyState !== WebSocket.OPEN || !term) return;
		const msg = JSON.stringify({ type: "resize", cols: term.cols, rows: term.rows });
		ws.send(msg);
	}

	onMount(() => {
		if (!container) return;

		term = new XTerm({
			cols,
			rows,
			cursorBlink: true,
			fontSize: 13,
			fontFamily: 'Menlo, Monaco, "Courier New", monospace',
			theme: {
				background: "#0c0c0c",
				foreground: "#cccccc",
				cursor: "#ffffff",
				selectionBackground: "#264f78",
			},
		});

		fitAddon = new FitAddon();
		term.loadAddon(fitAddon);
		term.loadAddon(new WebLinksAddon());

		term.onData((data: string) => {
			if (ws && ws.readyState === WebSocket.OPEN) {
				ws.send(data);
			}
		});

		term.onResize(() => {
			sendResize();
		});

		term.open(container);
		fitAddon.fit();

		resizeObserver = new ResizeObserver(() => {
			if (fitAddon) fitAddon.fit();
		});
		resizeObserver.observe(container);

		connect();

		return () => {
			resizeObserver?.disconnect();
			ws?.close();
			term?.dispose();
		};
	});
</script>

<div class="rounded-lg border bg-zinc-950 overflow-hidden">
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

	<!-- Terminal container -->
	<div bind:this={container} class="p-1" style="min-height: 400px;"></div>
</div>
