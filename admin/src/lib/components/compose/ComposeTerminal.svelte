<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/compose/general/show.tsx
  //! (DockerTerminalModal usage within compose general settings)
  //!
  //! Also references: dokploy/apps/dokploy/components/dashboard/docker/terminal/docker-terminal-modal.tsx
  //! and dokploy/apps/dokploy/components/dashboard/settings/web-server/docker-terminal-modal.tsx
  //!
  //! Compose-level terminal dialog: opens a full modal with a container
  //! selector dropdown, then connects to the selected container's terminal
  //! via xterm.js over WebSocket.
  //!
  //! Visual parity: matches Dokploy's DockerTerminalModal exactly —
  //! same Dialog structure with sm:max-w-7xl, same DialogHeader with
  //! "Docker Terminal" title and "Easy way to access to docker container"
  //! description, same Select container selector with Badge state indicators,
  //! same nested confirm dialog on close, same Escape key prevention.
  //!
  //! Props:
  //!   appName — compose app name used to fetch containers
  //!   serverId — optional server ID for remote containers
  //!   appType — compose type ("docker-compose" | "stack", default "docker-compose")
  //!   asButton — render trigger as a button instead of dropdown menu item
  //!   children — optional trigger element snippet
-->
<script lang="ts">
	import { onMount } from "svelte";
	import Loader2 from "@lucide/svelte/icons/loader-2";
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
	import {
		DropdownMenuItem,
	} from "$lib/components/ui/dropdown-menu";
	import { Button } from "$lib/components/ui/button";
	import { Badge } from "$lib/components/ui/badge";
	import {
		Select,
		SelectContent,
		SelectGroup,
		SelectItem,
		SelectLabel,
		SelectTrigger,
		SelectValue,
	} from "$lib/components/ui/select";
	import { useComposeContainers } from "$lib/api/queries/composes";
	import AppTerminal from "$lib/components/application/Terminal.svelte";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ComposeTerminalProps {
		/** Compose app name used to fetch containers */
		appName: string;
		/** Optional server ID for remote containers */
		serverId?: string;
		/** Compose type: "docker-compose" or "stack" */
		appType?: "docker-compose" | "stack";
		/** Whether to render trigger as a button instead of dropdown menu item */
		asButton?: boolean;
		/** Optional trigger element snippet */
		children?: Snippet;
	}

	let {
		appName,
		serverId,
		appType = "docker-compose",
		asButton = false,
		children,
	}: ComposeTerminalProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let mainDialogOpen = $state(false);
	let confirmDialogOpen = $state(false);
	let containerId = $state<string | undefined>();
	let terminalKey = $state(`compose-terminal-${Date.now()}`);

	// ── Queries ──────────────────────────────────────────────────────────

	const { data, isPending } = useComposeContainers(appName, appType, serverId);

	// ── Helpers ──────────────────────────────────────────────────────────

	function getTerminalKey(): string {
		return `compose-terminal-${Date.now()}`;
	}

	// ── Handlers ─────────────────────────────────────────────────────────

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

	function handleContainerSelect(value: string) {
		containerId = value;
		terminalKey = getTerminalKey();
	}

	// ── Badge state color helper ─────────────────────────────────────────

	function badgeVariant(state: string): "default" | "secondary" | "destructive" | "outline" {
		switch (state) {
			case "running":
				return "default";
			case "exited":
				return "secondary";
			case "dead":
			case "paused":
				return "destructive";
			default:
				return "outline";
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's DockerTerminalModal exactly.
  Dialog with sm:max-w-7xl, Escape key prevention,
  "Docker Terminal" title, "Easy way to access to docker container" description.
  Container selector: Select with Badge state indicators per container.
  Nested confirm dialog: "Are you sure you want to close the terminal?"
-->
<Dialog bind:open={mainDialogOpen} onOpenChange={handleMainDialogOpenChange}>
	{#if asButton}
		<DialogTrigger>
			{#if children}
				{@render children()}
			{:else}
				<Button variant="outline" class="flex items-center gap-1.5">
					<Terminal class="h-4 w-4" />
					Open Terminal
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
			<DialogTitle>Docker Terminal</DialogTitle>
			<DialogDescription>Easy way to access to docker container</DialogDescription>
		</DialogHeader>

		<Select onValueChange={handleContainerSelect} value={containerId}>
			<SelectTrigger>
				{#if isPending}
					<div class="flex flex-row gap-2 items-center justify-center text-sm text-muted-foreground">
						<span>Loading...</span>
						<Loader2 class="animate-spin size-4" />
					</div>
				{:else}
					<SelectValue placeholder="Select a container" />
				{/if}
			</SelectTrigger>
			<SelectContent>
				<SelectGroup>
					{#each (data ?? []) as container}
						<SelectItem value={container.container_id}>
							<div class="flex items-center gap-1">
								<span>{container.name} ({container.container_id})</span>
								<Badge variant={badgeVariant(container.state)}>
									{container.state}
								</Badge>
							</div>
						</SelectItem>
					{/each}
					<SelectLabel>Containers ({data?.length ?? 0})</SelectLabel>
				</SelectGroup>
			</SelectContent>
		</Select>

		<div class="flex flex-col gap-4 h-[552px]">
			{#if containerId}
				{#key terminalKey}
					<AppTerminal
						id="compose-terminal"
						containerId={containerId}
						serverId={serverId}
						showShellSelector={true}
					/>
				{/key}
			{:else}
				<div class="flex items-center justify-center h-full text-muted-foreground text-sm">
					Select a container to open terminal
				</div>
			{/if}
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
