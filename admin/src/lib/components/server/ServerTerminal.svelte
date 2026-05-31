<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/web-server/terminal.tsx
  //!
  //! xterm.js terminal connected to a remote server via SSH WebSocket.
  //! Opens a WebSocket to /ws/terminal with the serverId parameter.
  //! For local server ("local"), includes optional port/username params.
  //!
  //! Visual parity: matches Dokploy's Terminal component exactly —
  //! same outer container w-full h-full bg-transparent border rounded-lg p-2,
  //! same xterm configuration (cursorBlink, lineHeight 1.4, convertEol),
  //! same transparent background, foreground "currentColor".
  //!
  //! Props:
  //!   id — unique DOM id for the terminal container element
  //!   serverId — server ID to connect to (use "local" for the local server)
  //!   port — SSH port (only used for local server, default 22)
  //!   username — SSH username (only used for local server, default "root")
-->
<script lang="ts">
	import { onMount } from "svelte";
	import { Terminal as XTerm } from "@xterm/xterm";
	import { FitAddon } from "@xterm/addon-fit";
	import { WebLinksAddon } from "@xterm/addon-web-links";
	import "@xterm/xterm/css/xterm.css";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ServerTerminalProps {
		/** Unique DOM id for the terminal container element */
		id: string;
		/** Server ID to connect to (use "local" for the local server) */
		serverId: string;
		/** SSH port (only used for local server, default 22) */
		port?: number;
		/** SSH username (only used for local server, default "root") */
		username?: string;
	}

	let {
		id,
		serverId,
		port = 22,
		username = "root",
	}: ServerTerminalProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let termContainer: HTMLDivElement | undefined = $state();
	let status = $state<"connecting" | "connected" | "disconnected">("connecting");

	// ── Internal refs (not reactive) ─────────────────────────────────────

	let term: XTerm | null = null;
	let fitAddon: FitAddon | null = null;
	let ws: WebSocket | null = null;
	let resizeObserver: ResizeObserver | null = null;

	// ── Derived ──────────────────────────────────────────────────────────

	let wsUrl = $derived.by(() => {
		const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
		const host = window.location.host;
		const params = new URLSearchParams();
		params.set("serverId", serverId);

		if (serverId === "local") {
			params.set("port", String(port));
			params.set("username", username);
		}

		return `${protocol}//${host}/terminal?${params}`;
	});

	// ── Connection ───────────────────────────────────────────────────────

	function connect() {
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
			fontSize: 13,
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

	// ── Public methods (via bind) ────────────────────────────────────────

	export function reconnect() {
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
  Visual parity: matches Dokploy's terminal.tsx layout exactly.
  Same outer container: flex flex-col gap-4.
  Same terminal wrapper: w-full h-full bg-transparent border rounded-lg p-2.
  Same inner div with id for xterm mounting, rounded-xl class.
-->
<div class="flex flex-col gap-4">
	<div class="w-full h-full bg-transparent border rounded-lg p-2">
		<div id={id} bind:this={termContainer} class="rounded-xl"></div>
	</div>
</div>
