<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/web-server/terminal-modal.tsx
  //! and dokploy/apps/dokploy/components/dashboard/settings/servers/show-servers.tsx
  //! (TerminalModal usage within server cards)
  //!
  //! Terminal session manager that opens a dialog modal with an SSH terminal
  //! connected to a remote server. Supports both dropdown-menu trigger and
  //! direct button trigger modes. Includes a close-confirmation dialog to
  //! prevent accidental terminal disconnection.
  //!
  //! Visual parity: matches Dokploy's TerminalModal exactly —
  //! same Dialog structure with sm:max-w-7xl, same DialogHeader with title
  //! showing server name, same description "Easy way to access the server",
  //! same h-[552px] terminal container, same nested confirm dialog with
  //! "Are you sure you want to close the terminal?" message.
  //!
  //! Props:
  //!   serverId — server ID to connect to (use "local" for the local server)
  //!   asButton — whether to render the trigger as a button instead of a dropdown menu item
  //!   children — trigger element snippet (button or menu item content)
-->
<script lang="ts">
	import Terminal from "@lucide/svelte/icons/terminal";
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
		DialogTrigger,
	} from "$lib/components/ui/dialog";
	import { Button } from "$lib/components/ui/button";
	import {
		DropdownMenuItem,
	} from "$lib/components/ui/dropdown-menu";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { apiFetch } from "$lib/api/client";
	import ServerTerminal from "./ServerTerminal.svelte";
	import type { Server } from "$lib/api/client";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface TerminalSessionProps {
		/** Server ID to connect to (use "local" for the local server) */
		serverId: string;
		/** Whether to render the trigger as a button instead of a dropdown menu item */
		asButton?: boolean;
		/** Trigger element snippet */
		children?: Snippet;
	}

	let {
		serverId,
		asButton = false,
		children,
	}: TerminalSessionProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let mainDialogOpen = $state(false);
	let confirmDialogOpen = $state(false);
	let terminalKey = $state(`terminal-${Date.now()}`);

	// ── Queries ──────────────────────────────────────────────────────────
	// For local server, skip the query — no remote server to look up.
	// For remote servers, fetch server details to show the name in the title.
	let isRemoteServer = $derived(serverId !== "local");
	const serverQuery = useQuery<Server>(
		() => apiFetch(`/servers/${serverId}`),
	);

	// ── Derived ──────────────────────────────────────────────────────────

	let serverName = $derived(
		serverQuery.data?.name ?? (isRemoteServer ? serverId : "Local"),
	);

	// ── Helpers ──────────────────────────────────────────────────────────

	function getTerminalKey(): string {
		return `terminal-${Date.now()}`;
	}

	// ── Handlers ─────────────────────────────────────────────────────────

	function handleMainDialogOpenChange(open: boolean) {
		if (!open) {
			// Show confirmation instead of closing directly
			confirmDialogOpen = true;
		} else {
			mainDialogOpen = open;
		}
	}

	function handleConfirmClose() {
		confirmDialogOpen = false;
		mainDialogOpen = false;
		// Generate a new key so the terminal reconnects fresh on next open
		terminalKey = getTerminalKey();
	}

	function handleCancelClose() {
		confirmDialogOpen = false;
	}

	function handleLocalConfigSave() {
		// Re-key terminal to reconnect with new local config
		terminalKey = getTerminalKey();
	}
</script>

<!--
  Visual parity: matches Dokploy's TerminalModal exactly.
  Same Dialog with sm:max-w-7xl, same onEscapeKeyDown prevention,
  same DialogHeader with "Terminal ({serverName})" title,
  same "Easy way to access the server" description,
  same h-[552px] terminal container,
  same nested confirm dialog with Cancel/Confirm buttons.
-->
<Dialog bind:open={mainDialogOpen} onOpenChange={handleMainDialogOpenChange}>
	{#if asButton}
		<DialogTrigger>
			{#if children}
				{@render children()}
			{:else}
				<Button variant="outline" size="icon" class="h-9 w-9">
					<Terminal class="h-4 w-4" />
				</Button>
			{/if}
		</DialogTrigger>
	{:else}
		<DropdownMenuItem
			class="w-full cursor-pointer space-x-3"
			onselect={(e: Event) => {
				e.preventDefault();
				mainDialogOpen = true;
			}}
		>
			{#if children}
				{@render children()}
			{:else}
				<div class="flex items-center gap-2">
					<Terminal class="h-4 w-4" />
					<span>Terminal</span>
				</div>
			{/if}
		</DropdownMenuItem>
	{/if}

	<DialogContent class="sm:max-w-7xl" onkeydown={(e) => { if (e.key === "Escape") e.preventDefault(); }}>
		<DialogHeader class="flex flex-col gap-1">
			<DialogTitle>Terminal ({serverName})</DialogTitle>
			<DialogDescription>Easy way to access the server</DialogDescription>
		</DialogHeader>

		{#if !isRemoteServer}
			<!-- Local server connection settings info -->
			<div class="text-sm text-muted-foreground">
				Using local server connection (port 22, user root)
			</div>
		{/if}

		<div class="flex flex-col gap-4 h-[552px]">
			{#key terminalKey}
				<ServerTerminal
					id="server-terminal"
					{serverId}
				/>
			{/key}
		</div>
	</DialogContent>
</Dialog>

<!-- Confirmation dialog when closing terminal -->
<Dialog bind:open={confirmDialogOpen} onOpenChange={(open) => { if (!open) confirmDialogOpen = false; }}>
	<DialogContent onkeydown={(e) => { if (e.key === "Escape") e.preventDefault(); }}>
		<DialogHeader>
			<DialogTitle>Are you sure you want to close the terminal?</DialogTitle>
			<DialogDescription>
				By clicking the confirm button, the terminal will be closed.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<Button variant="outline" onclick={handleCancelClose}>
				Cancel
			</Button>
			<Button onclick={handleConfirmClose}>
				Confirm
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
