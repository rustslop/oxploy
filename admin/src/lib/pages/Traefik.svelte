<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { FileCode2, AlertCircle, RefreshCw, Save, FilePlus2, Loader2, Trash2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card, CardHeader, CardTitle, CardDescription, CardContent } from "$lib/components/ui/card";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import {
		Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogClose,
	} from "$lib/components/ui/dialog";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { serverSettingsApi } from "$lib/api/client";

	// Traefik file manager. The /settings/traefik-file route is PATH-AWARE
	// (DIV-16/17): bare names resolve to dynamic/{name}.yml, dotted names
	// (e.g. traefik.yml, traefik.env) resolve exactly. The static tab still
	// uses /settings/traefik-config (typed load path); dynamic files can be
	// opened by name, listed from the directory view, and DELETED. Remaining
	// divergences logged in docs/ui-divergence.md (no per-server filter,
	// backend lists only the top-level traefik/ dir).
	let mode = $state<"static" | "dynamic">("static");
	let dynamicName = $state("");
	let fileContent = $state<string>("");
	let dirty = $state(false);
	let loadingFile = $state(false);
	let fileError = $state<string | null>(null);
	let newFileOpen = $state(false);
	let newFileName = $state("");
	let deleteFileOpen = $state(false);

	const directory = useQuery(() => serverSettingsApi.listTraefikFiles());
	const staticConfig = useQuery(() => serverSettingsApi.getTraefikConfig());
	const localProxy = useQuery(() => serverSettingsApi.getLocalProxy());

	$effect(() => {
		if (mode === "static" && staticConfig.data) {
			fileContent = staticConfig.data.config;
			dirty = false;
		}
	});

	async function openDynamic(name: string) {
		mode = "dynamic";
		dynamicName = name;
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

	const saveStaticMut = useMutation(
		() => serverSettingsApi.updateTraefikConfig(fileContent),
		{ onSuccess: () => { dirty = false; staticConfig.refetch(); } },
	);

	const saveDynamicMut = useMutation(
		() => serverSettingsApi.writeTraefikFile(dynamicName, fileContent),
		{ onSuccess: () => { dirty = false; } },
	);

	function skeletonContent(): string {
		return "http:\n  routers: {}\n  services: {}\n";
	}

	const createMut = useMutation(
		() => serverSettingsApi.writeTraefikFile(newFileName.trim(), skeletonContent()),
		{
			onSuccess: () => {
				const name = newFileName.trim();
				newFileOpen = false;
				newFileName = "";
				void openDynamic(name);
			},
		},
	);

	function handleSave() {
		if (mode === "static") saveStaticMut.mutate();
		else saveDynamicMut.mutate();
	}

	const deleteMut = useMutation(
		() => serverSettingsApi.deleteTraefikFile(dynamicName.trim()),
		{
			onSuccess: () => {
				deleteFileOpen = false;
				dynamicName = "";
				fileContent = "";
				fileError = null;
				mode = "static";
				directory.refetch();
			},
		},
	);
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
					Edit the static traefik.yml and the dynamic per-app configuration files.
				</CardDescription>
			</CardHeader>
			<CardContent class="space-y-2 py-8 border-t">
				{#if localProxy.data?.warning}
					<div class="flex items-start gap-2 rounded-md border border-amber-500/40 bg-amber-500/10 p-3 text-sm" role="alert">
						<AlertCircle class="mt-0.5 size-4 shrink-0 text-amber-500" />
						<span>
							<strong>Bring your own proxy.</strong>
							{localProxy.data.warning} Nothing on this page is read by a proxy on this host.
						</span>
					</div>
				{/if}
				<div class="flex flex-col lg:flex-row gap-4 md:gap-10 w-full">
					<!-- Sidebar -->
					<div class="flex flex-col gap-2 w-full lg:w-64 shrink-0">
						<div class="flex items-center justify-between">
							<span class="text-sm font-medium">Configs</span>
							<div class="flex gap-1">
								<Button variant="ghost" size="icon" class="size-7" onclick={() => { directory.refetch(); staticConfig.refetch(); }} aria-label="Refresh" title="Refresh">
									<RefreshCw class="size-3.5" />
								</Button>
								<Button variant="ghost" size="icon" class="size-7" onclick={() => (newFileOpen = true)} aria-label="New dynamic config" title="New dynamic config">
									<FilePlus2 class="size-3.5" />
								</Button>
							</div>
						</div>
						<button
							class="w-full flex items-center gap-2 rounded-md px-2.5 py-2 text-sm transition-colors text-left {mode === 'static' ? 'bg-muted font-medium' : 'hover:bg-muted/50 text-muted-foreground'}"
							onclick={() => (mode = "static")}
						>
							<FileCode2 class="size-4 shrink-0" />
							traefik.yml <span class="text-[10px] uppercase tracking-wider text-muted-foreground">static</span>
						</button>
						<div class="flex items-center gap-1.5 pt-1">
							<Input
								placeholder="dynamic config name…"
								bind:value={dynamicName}
								onkeydown={(e) => { if (e.key === "Enter" && dynamicName.trim()) openDynamic(dynamicName.trim()); }}
								aria-label="Dynamic config name"
							/>
							<Button variant="outline" size="sm" onclick={() => dynamicName.trim() && openDynamic(dynamicName.trim())} aria-label="Open dynamic config">Open</Button>
						</div>
						{#if directory.isLoading}
							<div class="flex flex-col gap-2 pt-2">
								{#each Array(3) as _}
									<Skeleton class="h-6 w-full rounded-md" />
								{/each}
							</div>
						{:else if directory.data}
							<p class="text-xs text-muted-foreground pt-2">Traefik dir contents:</p>
							<ul class="flex flex-col gap-0.5">
								{#each directory.data.files.filter((f) => !f.is_directory) as file (file.name)}
									<li>
										<Button
											variant="ghost"
											size="xs"
											class="w-full h-auto justify-start text-left text-xs text-muted-foreground font-mono px-2.5 py-1 truncate"
											onclick={() => openDynamic(file.name)}
											title="Open {file.name}"
										>{file.name}</Button>
									</li>
								{/each}
								{#each directory.data.files.filter((f) => f.is_directory) as dir (dir.name)}
									<li class="text-xs text-muted-foreground/60 font-mono px-2.5 py-1 truncate">{dir.name}/</li>
								{/each}
							</ul>
						{/if}
					</div>

					<!-- Editor -->
					<div class="flex flex-col gap-2 w-full min-w-0">
						<div class="flex items-center justify-between gap-2">
							<div class="flex items-center gap-2 min-w-0">
								<FileCode2 class="size-4 text-muted-foreground shrink-0" />
								<span class="text-sm font-medium truncate">
									{mode === "static" ? "traefik.yml (static)" : `dynamic/${dynamicName || "…"}.yml`}
								</span>
								{#if dirty}
									<span class="text-xs text-amber-600 shrink-0">unsaved</span>
								{/if}
							</div>
							<div class="flex items-center gap-1.5">
								<Button
									variant="outline"
									size="sm"
									onclick={handleSave}
									disabled={mode === "dynamic" && !dynamicName.trim()}
								>
									<Save class="size-3.5" />
									Save
								</Button>
								{#if mode === "dynamic" && dynamicName.trim()}
									<Button
										variant="outline"
										size="sm"
										class="text-red-600 hover:text-red-600"
										onclick={() => (deleteFileOpen = true)}
										aria-label="Delete dynamic config"
										title="Delete dynamic config"
									>
										<Trash2 class="size-3.5" />
									</Button>
								{/if}
							</div>
						</div>
						{#if saveStaticMut.error}
							<p class="text-xs text-red-600">{saveStaticMut.error}</p>
						{/if}
						{#if saveDynamicMut.error}
							<p class="text-xs text-red-600">{saveDynamicMut.error}</p>
						{/if}
						{#if mode === "dynamic" && loadingFile}
							<div class="flex items-center justify-center h-[55vh]">
								<Loader2 class="animate-spin size-8 text-muted-foreground" />
							</div>
						{:else if mode === "dynamic" && fileError}
							<div class="flex flex-col items-center justify-center gap-2 h-[55vh] text-sm text-muted-foreground">
								<AlertCircle class="size-8 text-red-500 opacity-60" />
								<span>{fileError}</span>
							</div>
						{:else if staticConfig.isLoading && mode === "static"}
							<div class="flex items-center justify-center h-[55vh]">
								<Loader2 class="animate-spin size-8 text-muted-foreground" />
							</div>
						{:else}
							<textarea
								class="dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 min-h-[55vh] rounded-lg border bg-transparent px-3 py-2 text-sm font-mono w-full outline-none resize-y"
								bind:value={fileContent}
								oninput={() => (dirty = true)}
								spellcheck="false"
							></textarea>
						{/if}
					</div>
				</div>
			</CardContent>
		</div>
	</Card>
</div>

<Dialog open={deleteFileOpen} onOpenChange={(v) => deleteFileOpen = v}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Delete Traefik config</DialogTitle>
			<DialogDescription>
				Permanently delete "{dynamicName}"? Routers served from this file stop applying immediately (Traefik reloads on file removal).
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button variant="destructive" onclick={() => deleteMut.mutate()} disabled={deleteMut.isPending}>
				{deleteMut.isPending ? "Deleting..." : "Delete"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<Dialog open={newFileOpen} onOpenChange={(v) => newFileOpen = v}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>New dynamic config</DialogTitle>
			<DialogDescription>
				Creates dynamic/{name}.yml with an empty router/service skeleton. Name is a bare slug (no path/extension).
			</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-4 py-4">
			<div class="flex flex-col gap-2">
				<Label for="new-traefik-file">Name</Label>
				<Input id="new-traefik-file" placeholder="my-app" bind:value={newFileName} />
			</div>
		</div>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button onclick={() => createMut.mutate()} disabled={!newFileName.trim() || createMut.isPending}>
				{createMut.isPending ? "Creating..." : "Create"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
