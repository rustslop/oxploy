<script lang="ts">
	import { onMount } from "svelte";

	let {
		wsUrl,
		maxLines = 2000,
		autoConnect = true,
		onMessage,
	}: {
		wsUrl: string;
		maxLines?: number;
		autoConnect?: boolean;
		onMessage?: (data: string) => void;
	} = $props();

	let status = $state<"connecting" | "connected" | "disconnected">("connecting");
	let ws: WebSocket | null = $state(null);

	function connect() {
		if (ws && (ws.readyState === WebSocket.CONNECTING || ws.readyState === WebSocket.OPEN)) {
			return;
		}

		status = "connecting";
		ws = new WebSocket(wsUrl);

		ws.onopen = () => {
			status = "connected";
		};

		ws.onmessage = (event) => {
			onMessage?.(typeof event.data === "string" ? event.data : String(event.data));
		};

		ws.onclose = () => {
			status = "disconnected";
		};

		ws.onerror = () => {
			status = "disconnected";
		};
	}

	function disconnect() {
		ws?.close();
		ws = null;
		status = "disconnected";
	}

	onMount(() => {
		if (autoConnect) {
			connect();
		}
		return () => {
			disconnect();
		};
	});

	// Expose status and control functions for parent components
	export { status, connect, disconnect };
</script>
