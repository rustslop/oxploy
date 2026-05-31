<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/docker/terminal/docker-terminal.tsx
  //! and dokploy/apps/dokploy/components/dashboard/settings/web-server/terminal.tsx
  //!
  //! xterm.js terminal with WebSocket connection for application containers.
  //! Uses TerminalToolbar for controls (clear, copy, font size, reconnect, shell selector).
  //!
  //! Visual parity: matches Dokploy's terminal layout exactly —
  //! same outer container rounded-lg border bg-zinc-950 overflow-hidden,
  //! same header bar with flex justify-between px-3 py-2 border-b bg-zinc-900,
  //! same terminal area with padding and min-height.
  //! xterm theme: cursorBlink, lineHeight 1.4, convertEol, transparent background,
  //! foreground "currentColor".
  //!
  //! Props:
  //!   id — unique DOM id for the terminal container element
  //!   containerId — Docker container ID to connect to
  //!   serverId — optional server ID for remote containers
  //!   wsEndpoint — WebSocket endpoint path (default: "/docker-container-terminal")
  //!   showShellSelector — whether to show the bash/sh selector (default: true)
-->
<script lang="ts">
	import { onMount } from "svelte";
	import { Terminal as XTerm } from "@xterm/xterm";
	import { FitAddon } from "@xterm/addon-fit";
	import { WebLinksAddon } from "@xterm/addon-web-links";
	import "@xterm/xterm/css/xterm.css";
	import TerminalToolbar from "./TerminalToolbar.svelte";
	import type { TerminalToolbarProps } from "./TerminalToolbar.svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface TerminalProps {
		/** Unique DOM id for the terminal container element */
		id: string;
		/** Docker container ID to connect to */
		containerId?: string;
		/** Server ID for remote containers */
		serverId?: string;
		/** WebSocket endpoint path (default: "/docker-container-terminal") */
		wsEndpoint?: string;
		/** Whether to show the bash/sh selector (default: true) */
		showShellSelector?: boolean;
	}

	let {
		id,
		containerId,
		serverId,
		wsEndpoint = "/docker-container-terminal",
		showShellSelector = true,
	}: TerminalProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let termContainer: HTMLDivElement | undefined = $state();
	let status = $state<"connecting" | "connected" | "disconnected">("connecting");
	let fontSize = $state(13);
	let activeShell = $state<"bash" | "sh">("bash");

	// ── Internal refs (not reactive) ─────────────────────────────────────

	let term: XTerm | null = null;
	let fitAddon: FitAddon | null = null;
	let ws: WebSocket | null = null;
	let resizeObserver: ResizeObserver | null = null;

	// ── Derived ──────────────────────────────────────────────────────────

	let wsUrl = $derived.by(() => {
		if (!containerId) return "";
		const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
		const host = window.location.host;
		const params = new URLSearchParams();
		params.set("containerId", containerId);
		params.set("activeWay", activeShell);
		if (serverId) {
			params.set("serverId", serverId);
		}
		return `${protocol}//${host}${wsEndpoint}?${params}`;
	});

	// ── Connection ───────────────────────────────────────────────────────

	function connect() {
		// Close existing connection if any
		disconnect();

		if (!wsUrl) return;

		status = "connecting";
		ws = new WebSocket(wsUrl);
		ws.binaryType = "arraybuffer";

		ws.onopen = () => {
			status = "connected";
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

	function disconnect() {
		if (ws) {
			if (ws.readyState === WebSocket.OPEN || ws.readyState === WebSocket.CONNECTING) {
				ws.close();
			}
			ws = null;
		}
	}

	function sendResize() {
		if (!ws || ws.readyState !== WebSocket.OPEN || !term) return;
		const msg = JSON.stringify({ type: "resize", cols: term.cols, rows: term.rows });
		ws.send(msg);
	}

	// ── Terminal lifecycle ───────────────────────────────────────────────

	function initTerminal() {
		if (!termContainer) return;

		// Clear any existing terminal
		const container = document.getElementById(id);
		if (container) {
			container.innerHTML = "";
		}

		term = new XTerm({
			cursorBlink: true,
			lineHeight: 1.4,
			convertEol: true,
			fontSize: fontSize,
			fontFamily: 'Menlo, Monaco, "Courier New", monospace',
			theme: {
				cursor: "#ffffff",
				background: "rgba(0, 0, 0, 0)",
				foreground: "currentColor",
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

		term.open(termContainer);
		fitAddon.fit();

		// Observe container resizes to refit
		resizeObserver = new ResizeObserver(() => {
			if (fitAddon) {
				try {
					fitAddon.fit();
				} catch {
					// Ignore fit errors during teardown
				}
			}
		});
		resizeObserver.observe(termContainer);
	}

	// ── Toolbar handlers ─────────────────────────────────────────────────

	function handleClear() {
		if (term) {
			term.clear();
		}
	}

	function handleCopy() {
		if (term) {
			const selection = term.getSelection();
			if (selection) {
				navigator.clipboard.writeText(selection);
			}
		}
	}

	function handleFontSizeChange(newSize: number) {
		fontSize = newSize;
		if (term) {
			term.options.fontSize = newSize;
		}
		if (fitAddon) {
			try {
				fitAddon.fit();
			} catch {
				// Ignore fit errors
			}
		}
	}

	function handleReconnect() {
		// Re-init terminal and reconnect
		if (term) {
			term.dispose();
			term = null;
		}
		if (resizeObserver) {
			resizeObserver.disconnect();
			resizeObserver = null;
		}
		initTerminal();
		connect();
	}

	function handleShellChange(shell: "bash" | "sh") {
		activeShell = shell;
		// Reconnect with new shell type
		if (term) {
			term.dispose();
			term = null;
		}
		if (resizeObserver) {
			resizeObserver.disconnect();
			resizeObserver = null;
		}
		initTerminal();
		connect();
	}

	// ── Lifecycle ────────────────────────────────────────────────────────

	onMount(() => {
		initTerminal();
		connect();

		return () => {
			resizeObserver?.disconnect();
			disconnect();
			term?.dispose();
		};
	});
</script>

<!--
  Visual parity: matches Dokploy's DockerTerminal and Terminal layout.
  Outer container: w-full h-full rounded-lg p-2 bg-transparent border (from docker-terminal)
  or rounded-lg border bg-zinc-950 overflow-hidden (from existing Terminal.svelte).
  We use the zinc-950 style consistent with the existing Oxploy terminal.
  TerminalToolbar sits in the header bar position.
  The xterm container gets the same styling: p-1 with min-height.
-->
<div class="flex flex-col gap-4">
	{#if showShellSelector && !containerId}
		<div class="flex flex-col gap-2 mt-4">
			<span class="text-sm text-muted-foreground">
				Select way to connect to <b class="text-foreground">{containerId ?? "container"}</b>
			</span>
		</div>
	{/if}

	<div class="rounded-lg border bg-zinc-950 overflow-hidden">
		<TerminalToolbar
			{status}
			activeShell={activeShell}
			{fontSize}
			onClear={handleClear}
			onCopy={handleCopy}
			onFontSizeChange={handleFontSizeChange}
			onReconnect={handleReconnect}
			onShellChange={showShellSelector ? handleShellChange : undefined}
		/>

		<div
			id={id}
			bind:this={termContainer}
			class="p-1"
			style="min-height: 400px;"
		></div>
	</div>
</div>
