<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { FileCode2, AlertCircle, RefreshCw, Save, FilePlus2, Folder, Loader2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card, CardHeader, CardTitle, CardDescription, CardContent } from "$lib/components/ui/card";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import {
		Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogClose,
	} from "$lib/components/ui/dialog";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { serverSettingsApi } from "$lib/api/client";

	// Plan task 8 — Traefik file manager: list/select/edit/create dynamic
	// config files (mirrors dokploy file-system/show-traefik-system.tsx).
	// Divergence (logged): no DELETE route server-side — file removal omitted;
	// no per-server filter (single self-hosted proxy).
	let selectedFile = $state<string | null>(null);
	let fileContent = $state<string>("");
	let dirty = $state(false);
	let loadingFile = $state(false);
	let fileError = $state<string | null>(null);
	let newFileOpen = $state(false);
	let newFileName = $state("");

	const directory = useQuery(() => serverSettingsApi.listTraefikFiles());

	async function openFile(name: string) {
		selectedFile = name;
		loadingFile = true;
		fileError = null;
		dirty = false;
		try {
			const result = await serverSettingsApi.readTraefikFile(name);
			fileContent = result.config ?? "";
		} catch (e) {
			fileError = e instanceof Error ? e.message : String(e);
			fileContent = "";
		} finally {
			loadingFile = false;
		}
	}

	const saveMut = useMutation(
		() => serverSettingsApi.writeTraefikFile(selectedFile ?? "", fileContent),
		{
			onSuccess: () => {
				dirty = false;
				directory.refetch();
			},
		},
	);

	function skeletonContent(): string {
		return "http:\n  routers: {}\n  services: {}\n";
	}

	const createMut = useMutation(
		() => serverSettingsApi.writeTraefikFile(`dynamic/${newFileName.trim()}`, skeletonContent()),
		{
			onSuccess: () => {
				const path = `dynamic/${newFileName.trim()}`;
				newFileOpen = false;
				newFileName = "";
				directory.refetch();
				void openFile(path);
			},
		},
	);

	$effect(() => {
		// Auto-select traefik.yml on first load.
		if (!selectedFile && directory.data?.files?.some((f) => f.name === "traefik.yml")) {
			void openFile("traefik.yml");
		}
	});
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl">
		<div class="rounded-xl bg-background shadow-md">
			<CardHeader>
				<CardTitle class="text-xl flex flex-row gap-2">
					<FileCode2 class="size-6 text-muted-foreground self-center" />
					Traefik
				</CardTitle>
				<CardDescription>
					View, edit and create Traefik configuration files (traefik.yml + dynamic configs).
				</CardDescription>
			</CardHeader>
			<CardContent class="space-y-2 py-8 border-t">
				<div class="flex flex-col lg:flex-row gap-4 md:gap-10 w-full">
					<!-- File list -->
					<div class="flex flex-col gap-2 w-full lg:w-64 shrink-0">
						<div class="flex items-center justify-between">
							<span class="text-sm font-medium">Files</span>
							<div class="flex gap-1">
								<Button variant="ghost" size="icon" class="size-7" onclick={() => directory.refetch()} aria-label="Refresh file list" title="Refresh">
									<RefreshCw class="size-3.5" />
								</Button>
								<Button variant="ghost" size="icon" class="size-7" onclick={() => (newFileOpen = true)} aria-label="New dynamic config" title="New file">
									<FilePlus2 class="size-3.5" />
								</Button>
							</div>
						</div>
						{#if directory.isLoading}
							<div class="flex flex-col gap-2">
								{#each Array(4) as _}
									<Skeleton class="h-9 w-full rounded-md" />
								{/each}
							</div>
						{:else if directory.error}
							<p class="text-sm text-red-600">{directory.error}</p>
						{:else}
							<ul class="flex flex-col gap-1">
								{#each directory.data?.files ?? [] as file (file.name)}
									<li>
										<button
											class="w-full flex items-center gap-2 rounded-md px-2.5 py-2 text-sm transition-colors text-left {selectedFile === file.name
												? "bg-muted font-medium"
												: 'hover:bg-muted/50 text-muted-foreground'}"
											onclick={() => openFile(file.name)}
										>
											{#if file.is_directory}
												<Folder class="size-4 shrink-0" />
											{:else}
												<FileCode2 class="size-4 shrink-0" />
											{/if}
											<span class="truncate">{file.name}</span>
										</button>
									</li>
								{/each}
							</ul>
						{/if}
					</div>

					<!-- Editor -->
					<div class="flex flex-col gap-2 w-full min-w-0">
						<div class="flex items-center justify-between gap-2">
							<div class="flex items-center gap-2 min-w-0">
								<FileCode2 class="size-4 text-muted-foreground shrink-0" />
								<span class="text-sm font-medium truncate">{selectedFile ?? "Select a file"}</span>
								{#if dirty}
									<span class="text-xs text-amber-600 shrink-0">unsaved</span>
								{/if}
							</div>
							<Button
								variant="outline"
								size="sm"
								onclick={() => saveMut.mutate()}
								disabled={!selectedFile || !dirty || saveMut.isPending}
							>
								<Save class="size-3.5" />
								{saveMut.isPending ? "Saving..." : "Save"}
							</Button>
						</div>
						{#if saveMut.error}
							<p class="text-xs text-red-600">{saveMut.error}</p>
						{/if}
						{#if loadingFile}
							<div class="flex items-center justify-center h-[55vh]">
								<Loader2 class="animate-spin size-8 text-muted-foreground" />
							</div>
						{:else if fileError}
							<div class="flex flex-col items-center justify-center gap-2 h-[55vh] text-sm text-muted-foreground">
								<AlertCircle class="size-8 text-red-500 opacity-60" />
								<span>{fileError}</span>
							</div>
						{:else if selectedFile}
							<textarea
								class="dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 min-h-[55vh] rounded-lg border bg-transparent px-3 py-2 text-sm font-mono w-full outline-none resize-y"
								bind:value={fileContent}
								oninput={() => (dirty = true)}
								spellcheck="false"
							></textarea>
						{:else}
							<div class="flex flex-col items-center justify-center gap-2 h-[55vh] text-muted-foreground">
								<FileCode2 class="size-8 opacity-40" />
								<span class="text-sm">Select a configuration file to view and edit it.</span>
							</div>
						{/if}
					</div>
				</div>
			</CardContent>
		</div>
	</Card>
</div>

<Dialog open={newFileOpen} onOpenChange={(v) => newFileOpen = v}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>New dynamic config</DialogTitle>
			<DialogDescription>
				Creates a file under the dynamic config directory with an empty router/service skeleton.
			</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-4 py-4">
			<div class="flex flex-col gap-2">
				<Label for="new-traefik-file">File name</Label>
				<Input id="new-traefik-file" placeholder="my-app.yml" bind:value={newFileName} />
			</div>
		</div>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button
				onclick={() => createMut.mutate()}
				disabled={!(newFileName.trim().endsWith(".yml") || newFileName.trim().endsWith(".yaml")) || createMut.isPending}
			>
				{createMut.isPending ? "Creating..." : "Create"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
