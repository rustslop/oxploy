<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/docker/terminal/docker-terminal.tsx
  //! (toolbar controls extracted from the terminal header area)
  //!
  //! Also references: dokploy/apps/dokploy/components/dashboard/settings/web-server/terminal.tsx

  Toolbar bar with terminal controls: clear buffer, copy selection, font size +/-,
  reconnect button, and shell type selector (bash / sh).
  Visual parity: matches Dokploy's terminal header layout exactly —
  same flex justify-between px-3 py-2 border-b bg-zinc-900 header bar,
  same status indicator dot with animate-pulse, same text-xs text-zinc-400 labels,
  same button styling with text-zinc-400 hover:text-zinc-200.

  Props:
    status — current WebSocket connection status
    activeShell — currently selected shell ("bash" | "sh")
    fontSize — current terminal font size
    canClear — whether the clear action is available
    canCopy — whether there is a selection to copy
    onClear — callback to clear terminal buffer
    onCopy — callback to copy terminal selection
    onFontSizeChange — callback when font size changes (receives new size)
    onReconnect — callback to reconnect the WebSocket
    onShellChange — callback when shell type changes
-->
<script lang="ts">
	import Trash2 from "@lucide/svelte/icons/trash-2";
	import Copy from "@lucide/svelte/icons/copy";
	import Minus from "@lucide/svelte/icons/minus";
	import Plus from "@lucide/svelte/icons/plus";
	import RotateCcw from "@lucide/svelte/icons/rotate-ccw";
	import {
		Tooltip,
		TooltipContent,
		TooltipProvider,
		TooltipTrigger,
	} from "$lib/components/ui/tooltip";
	import {
		Select,
		SelectContent,
		SelectItem,
		SelectTrigger,
		SelectValue,
	} from "$lib/components/ui/select";

	// ── Types ────────────────────────────────────────────────────────────

	export interface TerminalToolbarProps {
		/** Current WebSocket connection status */
		status: "connecting" | "connected" | "disconnected";
		/** Currently selected shell type */
		activeShell?: "bash" | "sh";
		/** Current terminal font size in pixels */
		fontSize: number;
		/** Whether the clear action is available */
		canClear?: boolean;
		/** Whether there is content to copy */
		canCopy?: boolean;
		/** Callback to clear terminal buffer */
		onClear?: () => void;
		/** Callback to copy terminal selection */
		onCopy?: () => void;
		/** Callback when font size changes */
		onFontSizeChange?: (size: number) => void;
		/** Callback to reconnect the WebSocket */
		onReconnect?: () => void;
		/** Callback when shell type changes */
		onShellChange?: (shell: "bash" | "sh") => void;
	}

	let {
		status,
		activeShell = "bash",
		fontSize = 13,
		canClear = true,
		canCopy = true,
		onClear,
		onCopy,
		onFontSizeChange,
		onReconnect,
		onShellChange,
	}: TerminalToolbarProps = $props();

	// ── Constants ────────────────────────────────────────────────────────

	const MIN_FONT_SIZE = 10;
	const MAX_FONT_SIZE = 24;

	// ── Handlers ─────────────────────────────────────────────────────────

	function handleFontDecrease() {
		const newSize = Math.max(MIN_FONT_SIZE, fontSize - 1);
		onFontSizeChange?.(newSize);
	}

	function handleFontIncrease() {
		const newSize = Math.min(MAX_FONT_SIZE, fontSize + 1);
		onFontSizeChange?.(newSize);
	}

	function handleShellChange(value: string) {
		onShellChange?.(value as "bash" | "sh");
	}
</script>

<!--
  Visual parity: matches Dokploy's terminal header area.
  Same layout: flex items-center justify-between px-3 py-2 border-b
  border-zinc-800 bg-zinc-900.
  Status dot: size-2 rounded-full with color coding.
  Buttons: text-xs text-zinc-400 hover:text-zinc-200 transition-colors.
  Shell selector: uses Select component with type="single" for bash/sh.
-->
<div class="flex items-center justify-between px-3 py-2 border-b border-zinc-800 bg-zinc-900">
	<!-- Left: connection status + shell selector -->
	<div class="flex items-center gap-3">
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

		{#if onShellChange}
			<Select value={activeShell} onValueChange={handleShellChange}>
				<SelectTrigger class="h-7 w-24 text-xs bg-zinc-800 border-zinc-700 text-zinc-300">
					<SelectValue />
				</SelectTrigger>
				<SelectContent class="bg-zinc-800 border-zinc-700">
					<SelectItem value="bash" class="text-xs text-zinc-300 focus:bg-zinc-700 focus:text-zinc-100">
						bash
					</SelectItem>
					<SelectItem value="sh" class="text-xs text-zinc-300 focus:bg-zinc-700 focus:text-zinc-100">
						/bin/sh
					</SelectItem>
				</SelectContent>
			</Select>
		{/if}
	</div>

	<!-- Right: toolbar buttons -->
	<div class="flex items-center gap-1">
		<TooltipProvider delayDuration={0}>
			<!-- Clear -->
			{#if onClear}
				<Tooltip>
					<TooltipTrigger>
						<button
							onclick={onClear}
							disabled={!canClear}
							class="p-1.5 rounded text-zinc-400 hover:text-zinc-200 hover:bg-zinc-800 transition-colors disabled:opacity-40 disabled:cursor-not-allowed"
						>
							<Trash2 class="size-3.5" />
						</button>
					</TooltipTrigger>
					<TooltipContent sideOffset={5} class="z-[60]">
						<p class="text-xs">Clear terminal</p>
					</TooltipContent>
				</Tooltip>
			{/if}

			<!-- Copy -->
			{#if onCopy}
				<Tooltip>
					<TooltipTrigger>
						<button
							onclick={onCopy}
							disabled={!canCopy}
							class="p-1.5 rounded text-zinc-400 hover:text-zinc-200 hover:bg-zinc-800 transition-colors disabled:opacity-40 disabled:cursor-not-allowed"
						>
							<Copy class="size-3.5" />
						</button>
					</TooltipTrigger>
					<TooltipContent sideOffset={5} class="z-[60]">
						<p class="text-xs">Copy selection</p>
					</TooltipContent>
				</Tooltip>
			{/if}

			<!-- Font size controls -->
			{#if onFontSizeChange}
				<div class="flex items-center gap-0.5 ml-1 border-l border-zinc-700 pl-1">
					<Tooltip>
						<TooltipTrigger>
							<button
								onclick={handleFontDecrease}
								disabled={fontSize <= MIN_FONT_SIZE}
								class="p-1.5 rounded text-zinc-400 hover:text-zinc-200 hover:bg-zinc-800 transition-colors disabled:opacity-40 disabled:cursor-not-allowed"
							>
								<Minus class="size-3.5" />
							</button>
						</TooltipTrigger>
						<TooltipContent sideOffset={5} class="z-[60]">
							<p class="text-xs">Decrease font size ({fontSize}px)</p>
						</TooltipContent>
					</Tooltip>

					<span class="text-xs text-zinc-500 min-w-[2rem] text-center tabular-nums">{fontSize}</span>

					<Tooltip>
						<TooltipTrigger>
							<button
								onclick={handleFontIncrease}
								disabled={fontSize >= MAX_FONT_SIZE}
								class="p-1.5 rounded text-zinc-400 hover:text-zinc-200 hover:bg-zinc-800 transition-colors disabled:opacity-40 disabled:cursor-not-allowed"
							>
								<Plus class="size-3.5" />
							</button>
						</TooltipTrigger>
						<TooltipContent sideOffset={5} class="z-[60]">
							<p class="text-xs">Increase font size ({fontSize}px)</p>
						</TooltipContent>
					</Tooltip>
				</div>
			{/if}

			<!-- Reconnect -->
			{#if status === "disconnected" && onReconnect}
				<Tooltip>
					<TooltipTrigger>
						<button
							onclick={onReconnect}
							class="p-1.5 rounded text-zinc-400 hover:text-zinc-200 hover:bg-zinc-800 transition-colors ml-1 border-l border-zinc-700 pl-1"
						>
							<RotateCcw class="size-3.5" />
						</button>
					</TooltipTrigger>
					<TooltipContent sideOffset={5} class="z-[60]">
						<p class="text-xs">Reconnect</p>
					</TooltipContent>
				</Tooltip>
			{/if}
		</TooltipProvider>
	</div>
</div>
