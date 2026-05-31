<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/docker/terminal/docker-terminal-modal.tsx
  //! (used within show-compose-containers.tsx ContainerRow)
  //!
  //! Also references: dokploy/apps/dokploy/components/dashboard/compose/containers/show-compose-containers.tsx
  //!
  //! Service-level terminal dialog for an individual compose service container.
  //! Triggered from a dropdown menu item in the container row actions.
  //! Opens a modal with xterm.js connected directly to the specified container.
  //! Includes close-confirmation dialog to prevent accidental disconnection.
  //!
  //! Visual parity: matches Dokploy's DockerTerminalModal exactly —
  //! same Dialog structure with sm:max-w-7xl, same DialogHeader with
  //! "Docker Terminal" title and "Easy way to access to docker container"
  //! description, same nested confirm dialog with Cancel/Confirm buttons,
  //! same Escape key prevention on both dialogs.
  //!
  //! Props:
  //!   containerId — Docker container ID to connect to
  //!   containerName — container name shown in the terminal header
  //!   serverId — optional server ID for remote containers
  //!   children — optional trigger element snippet
-->
<script lang="ts">
	import TerminalIcon from "@lucide/svelte/icons/terminal";
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
	} from "$lib/components/ui/dialog";
	import {
		DropdownMenuItem,
	} from "$lib/components/ui/dropdown-menu";
	import { Button } from "$lib/components/ui/button";
	import AppTerminal from "$lib/components/application/Terminal.svelte";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ServiceTerminalProps {
		/** Docker container ID to connect to */
		containerId: string;
		/** Container name shown in the terminal header */
		containerName?: string;
		/** Optional server ID for remote containers */
		serverId?: string;
		/** Optional trigger element snippet */
		children?: Snippet;
	}

	let {
		containerId,
		containerName,
		serverId,
		children,
	}: ServiceTerminalProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let mainDialogOpen = $state(false);
	let confirmDialogOpen = $state(false);
	let terminalKey = $state(`service-terminal-${Date.now()}`);

	// ── Helpers ──────────────────────────────────────────────────────────

	function getTerminalKey(): string {
		return `service-terminal-${Date.now()}`;
	}

	// ── Handlers ─────────────────────────────────────────────────────────

	function handleMenuItemSelect(e: Event) {
		e.preventDefault();
		mainDialogOpen = true;
	}

	function handleMainDialogOpenChange(open: boolean) {
		if (!open) {
			confirmDialogOpen = true;
		} else {
			mainDialogOpen = open;
		}
	}

	function handleConfirmClose() {
		confirmDialogOpen = false;
		mainDialogOpen = false;
		terminalKey = getTerminalKey();
	}

	function handleCancelClose() {
		confirmDialogOpen = false;
	}
</script>

<!--
  Visual parity: matches Dokploy's DockerTerminalModal exactly.
  DropdownMenuItem trigger with cursor-pointer and space-x-3.
  Dialog with sm:max-w-7xl, Escape key prevention.
  Same header: "Docker Terminal" title, description.
  Same terminal container: flex flex-col gap-4.
  Same nested confirm dialog.
-->
<DropdownMenuItem
	class="w-full cursor-pointer space-x-3"
	onselect={handleMenuItemSelect}
>
	{#if children}
		{@render children()}
	{:else}
		<div class="flex items-center gap-2">
			<TerminalIcon class="h-4 w-4" />
			<span>Terminal</span>
		</div>
	{/if}
</DropdownMenuItem>

<!-- Main terminal dialog -->
<Dialog bind:open={mainDialogOpen} onOpenChange={handleMainDialogOpenChange}>
	<DialogContent class="sm:max-w-7xl" onkeydown={(e) => { if (e.key === "Escape") e.preventDefault(); }}>
		<DialogHeader class="flex flex-col gap-1">
			<DialogTitle>Docker Terminal</DialogTitle>
			<DialogDescription>
				Easy way to access to docker container
				{#if containerName}
					<span class="font-medium text-foreground"> — {containerName}</span>
				{/if}
			</DialogDescription>
		</DialogHeader>

		<div class="flex flex-col gap-4 h-[552px]">
			{#key terminalKey}
				<AppTerminal
					id="service-terminal"
					{containerId}
					{serverId}
					showShellSelector={true}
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
