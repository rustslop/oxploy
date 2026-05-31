<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/file-system/show-traefik-system.tsx
  //!
  //! Remote file browser with tree view on the left and file viewer on the right.
  //! Fetches the directory tree from the server API, renders it in a FileTree,
  //! and opens selected files in the FileViewer.
  //!
  //! Visual parity: matches Dokploy's ShowTraefikSystem exactly:
  //!   - Card with bg-sidebar p-2.5 rounded-xl
  //!   - Inner rounded-xl bg-background shadow-md
  //!   - CardHeader with FileIcon + "Traefik File System" title
  //!   - AlertBlock warning about invalid configs
  //!   - Flex row layout: FileTree (lg:max-w-[19rem]) + FileViewer
  //!   - Loading state: Loader2 + "Loading..." centered
  //!   - Empty state: Folder icon + message
  //!   - No file selected state: FileIcon + "No file selected"
-->
<script lang="ts">
	import FileIcon from "@lucide/svelte/icons/file";
	import Folder from "@lucide/svelte/icons/folder";
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import Workflow from "@lucide/svelte/icons/workflow";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { apiFetch } from "$lib/api/client";
	import FileTree from "./FileTree.svelte";
	import FileViewer from "./FileViewer.svelte";
	import type { TreeDataItem } from "./FileTree.svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface FileBrowserProps {
		/** Server ID (optional — uses local server if omitted) */
		serverId?: string;
	}

	let { serverId }: FileBrowserProps = $props();

	// ── State ────────────────────────────────────────────────────────────
	let selectedFile = $state<string | null>(null);

	// ── Queries ──────────────────────────────────────────────────────────
	const directoriesQuery = useQuery<TreeDataItem[]>(
		() => apiFetch(`/servers/${serverId || "local"}/traefik/directories`),
	);

	// ── Derived ──────────────────────────────────────────────────────────
	let directories = $derived(directoriesQuery.data);
	let isLoading = $derived(directoriesQuery.isLoading);
	let isError = $derived(!!directoriesQuery.error);
	let errorMsg = $derived(directoriesQuery.error);
	let isEmpty = $derived(
		directories !== null &&
		Array.isArray(directories) &&
		directories.length === 0,
	);

	// ── Handlers ─────────────────────────────────────────────────────────
	function handleSelectChange(item: TreeDataItem | undefined) {
		selectedFile = item?.id || null;
	}
</script>

<!--
  Visual parity: matches Dokploy's ShowTraefikSystem layout exactly.
  Same Card with bg-sidebar p-2.5, same inner rounded-xl bg-background shadow-md,
  same CardHeader with FileIcon, same flex row with FileTree + FileViewer.
-->
<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl">
		<div class="rounded-xl bg-background shadow-md">
			<CardHeader>
				<CardTitle class="text-xl flex flex-row gap-2">
					<FileIcon class="size-6 text-muted-foreground self-center" />
					Traefik File System
				</CardTitle>
				<CardDescription>
					Manage all the files and directories in {"'/etc/dokploy/traefik'"}
					.
				</CardDescription>

				<AlertBlock type="warning">
					Adding invalid configuration to existing files, can break your
					Traefik instance, preventing access to your applications.
				</AlertBlock>
			</CardHeader>
			<CardContent class="space-y-2 py-8 border-t">
				<div>
					<div class="flex flex-col lg:flex-row gap-4 md:gap-10 w-full">
						{#if isError}
							<AlertBlock type="error" class="w-full">
								{errorMsg || "Failed to load directories"}
							</AlertBlock>
						{/if}

						{#if isLoading}
							<div class="w-full flex-col gap-2 flex items-center justify-center h-[55vh]">
								<span class="text-muted-foreground text-lg font-medium">
									Loading...
								</span>
								<Loader2 class="animate-spin size-8 text-muted-foreground" />
							</div>
						{/if}

						{#if isEmpty}
							<div class="w-full flex-col gap-2 flex items-center justify-center h-[55vh]">
								<span class="text-muted-foreground text-lg font-medium">
									No directories or files detected in {"'/etc/dokploy/traefik'"}
								</span>
								<Folder class="size-8 text-muted-foreground" />
							</div>
						{/if}

						{#if directories && directories.length > 0}
							<FileTree
								data={directories}
								class="lg:max-w-[19rem] w-full lg:h-[660px] border rounded-lg"
								onSelectChange={handleSelectChange}
								folderIcon={Folder}
								itemIcon={Workflow}
							/>
							<div class="w-full">
								{#if selectedFile}
									<FileViewer path={selectedFile} {serverId} />
								{:else}
									<div class="h-full w-full flex-col gap-2 flex items-center justify-center">
										<span class="text-muted-foreground text-lg font-medium">
											No file selected
										</span>
										<FileIcon class="size-8 text-muted-foreground" />
									</div>
								{/if}
							</div>
						{/if}
					</div>
				</div>
			</CardContent>
		</div>
	</Card>
</div>
