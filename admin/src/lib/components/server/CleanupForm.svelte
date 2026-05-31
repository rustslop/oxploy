<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/actions/show-storage-actions.tsx

  Dropdown menu with individual Docker cleanup actions: prune unused images,
  unused volumes, stopped containers, Docker builder cache, monitoring data,
  patch caches, and a "Clean all" action. Matches Dokploy's ShowStorageActions
  exactly — same DropdownMenu structure, same action labels, same button variant.

  Props:
    serverId — optional server ID for remote server cleanup
    onCleanup — callback after any cleanup action completes (for parent refresh)
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import Image from "@lucide/svelte/icons/image";
	import HardDrive from "@lucide/svelte/icons/hard-drive";
	import Container from "@lucide/svelte/icons/container";
	import Wrench from "@lucide/svelte/icons/wrench";
	import Monitor from "@lucide/svelte/icons/monitor";
	import FileCode from "@lucide/svelte/icons/file-code";
	import AlertTriangle from "@lucide/svelte/icons/alert-triangle";
	import { Button } from "$lib/components/ui/button";
	import {
		DropdownMenu,
		DropdownMenuContent,
		DropdownMenuGroup,
		DropdownMenuItem,
		DropdownMenuLabel,
		DropdownMenuSeparator,
		DropdownMenuTrigger,
	} from "$lib/components/ui/dropdown-menu";
	import Spinner from "$lib/components/shared/Spinner.svelte";
	import {
		useCleanUnusedImages,
		useCleanUnusedVolumes,
		useCleanStoppedContainers,
		useCleanDockerBuilder,
		useCleanMonitoring,
		useCleanAll,
		useCleanPatchRepos,
	} from "$lib/api/queries/docker";

	// ── Types ────────────────────────────────────────────────────────────

	export interface CleanupFormProps {
		/** Optional server ID for remote server cleanup */
		serverId?: string;
		/** Callback after any cleanup action completes (for parent refresh) */
		onCleanup?: () => void;
	}

	let { serverId, onCleanup }: CleanupFormProps = $props();

	// ── Mutations ────────────────────────────────────────────────────────

	const cleanImages = useCleanUnusedImages(serverId);
	const cleanVolumes = useCleanUnusedVolumes(serverId);
	const cleanContainers = useCleanStoppedContainers(serverId);
	const cleanBuilder = useCleanDockerBuilder(serverId);
	const cleanMonitor = useCleanMonitoring();
	const cleanEverything = useCleanAll(serverId);
	const cleanPatches = useCleanPatchRepos(serverId);

	// ── Derived ──────────────────────────────────────────────────────────

	let isAnyLoading = $derived(
		cleanImages.isPending ||
		cleanVolumes.isPending ||
		cleanContainers.isPending ||
		cleanBuilder.isPending ||
		cleanMonitor.isPending ||
		cleanEverything.isPending ||
		cleanPatches.isPending,
	);

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleCleanImages() {
		try {
			await cleanImages.mutate();
			toast.success("Cleaned images");
			onCleanup?.();
		} catch {
			toast.error("Error cleaning images");
		}
	}

	async function handleCleanVolumes() {
		try {
			await cleanVolumes.mutate();
			toast.success("Cleaned volumes");
			onCleanup?.();
		} catch {
			toast.error("Error cleaning volumes");
		}
	}

	async function handleCleanContainers() {
		try {
			await cleanContainers.mutate();
			toast.success("Stopped containers cleaned");
			onCleanup?.();
		} catch {
			toast.error("Error cleaning stopped containers");
		}
	}

	async function handleCleanPatchRepos() {
		try {
			await cleanPatches.mutate();
			toast.success("Cleaned Patch Caches");
			onCleanup?.();
		} catch {
			toast.error("Error cleaning Patch Caches");
		}
	}

	async function handleCleanBuilder() {
		try {
			await cleanBuilder.mutate();
			toast.success("Cleaned Docker Builder");
			onCleanup?.();
		} catch {
			toast.error("Error cleaning Docker Builder");
		}
	}

	async function handleCleanMonitoring() {
		try {
			await cleanMonitor.mutate();
			toast.success("Cleaned Monitoring");
			onCleanup?.();
		} catch {
			toast.error("Error cleaning Monitoring");
		}
	}

	async function handleCleanAll() {
		try {
			await cleanEverything.mutate();
			toast.success("Cleaning in progress... Please wait");
			onCleanup?.();
		} catch {
			toast.error("Error cleaning all");
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's ShowStorageActions exactly.
  Same DropdownMenu with "Space" button trigger, same action items layout,
  same icon + label pattern for each cleanup action, same toast messages.
  Button uses variant="outline" matching Dokploy's outline Button.
-->
<DropdownMenu>
	<DropdownMenuTrigger disabled={isAnyLoading}>
		<Button variant="outline" disabled={isAnyLoading}>
			{#if isAnyLoading}
				<Spinner size="sm" class="mr-1" />
			{/if}
			Space
		</Button>
	</DropdownMenuTrigger>
	<DropdownMenuContent class="w-64" align="start">
		<DropdownMenuLabel>Actions</DropdownMenuLabel>
		<DropdownMenuSeparator />
		<DropdownMenuGroup>
			<DropdownMenuItem class="w-full cursor-pointer" onclick={handleCleanImages}>
				<div class="flex items-center gap-2">
					<Image class="size-4 text-muted-foreground" />
					<span>Clean unused images</span>
				</div>
			</DropdownMenuItem>

			<DropdownMenuItem class="w-full cursor-pointer" onclick={handleCleanVolumes}>
				<div class="flex items-center gap-2">
					<HardDrive class="size-4 text-muted-foreground" />
					<span>Clean unused volumes</span>
				</div>
			</DropdownMenuItem>

			<DropdownMenuItem class="w-full cursor-pointer" onclick={handleCleanContainers}>
				<div class="flex items-center gap-2">
					<Container class="size-4 text-muted-foreground" />
					<span>Clean stopped containers</span>
				</div>
			</DropdownMenuItem>

			<DropdownMenuItem class="w-full cursor-pointer" onclick={handleCleanPatchRepos}>
				<div class="flex items-center gap-2">
					<FileCode class="size-4 text-muted-foreground" />
					<span>Clean Patch Caches</span>
				</div>
			</DropdownMenuItem>

			<DropdownMenuItem class="w-full cursor-pointer" onclick={handleCleanBuilder}>
				<div class="flex items-center gap-2">
					<Wrench class="size-4 text-muted-foreground" />
					<span>Clean Docker Builder & System</span>
				</div>
			</DropdownMenuItem>

			{#if !serverId}
				<DropdownMenuItem class="w-full cursor-pointer" onclick={handleCleanMonitoring}>
					<div class="flex items-center gap-2">
						<Monitor class="size-4 text-muted-foreground" />
						<span>Clean Monitoring</span>
					</div>
				</DropdownMenuItem>
			{/if}

			<DropdownMenuSeparator />

			<DropdownMenuItem class="w-full cursor-pointer" onclick={handleCleanAll}>
				<div class="flex items-center gap-2">
					<AlertTriangle class="size-4 text-destructive" />
					<span class="text-destructive font-medium">Clean all</span>
				</div>
			</DropdownMenuItem>
		</DropdownMenuGroup>
	</DropdownMenuContent>
</DropdownMenu>
