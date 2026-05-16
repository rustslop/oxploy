<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Container, Box, Network, HardDrive, AlertCircle, Terminal, Upload, CheckCircle2, XCircle, X, FolderOpen, File, ChevronRight } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import {
		Dialog,
		DialogContent,
		DialogHeader,
		DialogTitle,
	} from "$lib/components/ui/dialog";
	import TerminalComponent from "$lib/components/Terminal.svelte";
	import { dockerApi } from "$lib/api/client";
	import DataTable from "$lib/components/DataTable.svelte";
	import type { ColumnDef } from "@tanstack/svelte-table";
	import { renderSnippet } from "@tanstack/svelte-table";

	// Toast state
	let toast: { ok: boolean; message: string } | null = $state(null);
	function showToast(ok: boolean, message: string) {
		toast = { ok, message };
		setTimeout(() => { toast = null; }, 4000);
	}

	const tabs = [
		{ id: "containers", label: "Containers", icon: Container },
		{ id: "images", label: "Images", icon: Box },
		{ id: "networks", label: "Networks", icon: Network },
		{ id: "volumes", label: "Volumes", icon: HardDrive },
		{ id: "files", label: "Files", icon: FolderOpen },
	] as const;

	type TabId = (typeof tabs)[number]["id"];

	let activeTab = $state<TabId>("containers");

	const containers = useQuery(() => dockerApi.containers(), 10_000);
	const images = useQuery(() => dockerApi.images());
	const networks = useQuery(() => dockerApi.networks());
	const volumes = useQuery(() => dockerApi.volumes());

	const statusDot: Record<string, string> = {
		running: "bg-emerald-500",
		exited: "bg-red-500",
		paused: "bg-amber-500",
		restarting: "bg-amber-500",
		created: "bg-muted-foreground/40",
	};

	function formatSize(bytes: number): string {
		if (bytes < 1024) return `${bytes} B`;
		if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
		if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
		return `${(bytes / (1024 * 1024 * 1024)).toFixed(1)} GB`;
	}

	let selectedContainer: string | null = $state(null);
	let containerLogs: string[] = $state([]);
	let logsStatus = $state<"connecting" | "connected" | "disconnected">("disconnected");
	let ws: WebSocket | null = $state(null);
	let logContainer: HTMLDivElement | undefined = $state();
	let autoScroll = $state(true);
	let terminalContainerId = $state<string | null>(null);
	let terminalContainerName = $state("");
	let uploadingContainer: string | null = $state(null);

	// ── File browser state ───────────────────────────────────────────────
	interface FileEntry {
		path: string;
		type: "file" | "dir";
		size?: number;
	}

	let fileBrowserContainerId = $state<string | null>(null);
	let fileBrowserContainerName = $state("");
	let fileBrowserPath = $state("/");
	let fileBrowserEntries = $state<FileEntry[]>([]);
	let fileBrowserLoading = $state(false);
	let fileBrowserError = $state<string | null>(null);

	async function browseContainerFiles(containerId: string, containerName: string, path?: string) {
		fileBrowserContainerId = containerId;
		fileBrowserContainerName = containerName;
		fileBrowserPath = path ?? "/";
		fileBrowserLoading = true;
		fileBrowserError = null;
		fileBrowserEntries = [];

		try {
			const res = await fetch(
				`/api/v1/docker/containers/${containerId}/files?path=${encodeURIComponent(fileBrowserPath)}`,
				{ credentials: "include" },
			);
			if (!res.ok) {
				const body = await res.json().catch(() => ({}));
				throw new Error((body as Record<string, string>).detail || res.statusText);
			}
			const data = await res.json() as { entries: FileEntry[] };
			fileBrowserEntries = data.entries ?? [];
		} catch (e) {
			fileBrowserError = e instanceof Error ? e.message : "Failed to list files";
		} finally {
			fileBrowserLoading = false;
		}
	}

	function navigateToDir(dirName: string) {
		const newPath = fileBrowserPath === "/"
			? `/${dirName}`
			: `${fileBrowserPath}/${dirName}`;
		if (fileBrowserContainerId) {
			browseContainerFiles(fileBrowserContainerId, fileBrowserContainerName, newPath);
		}
	}

	function navigateUp() {
		if (fileBrowserPath === "/") return;
		const parts = fileBrowserPath.split("/").filter(Boolean);
		parts.pop();
		const parentPath = parts.length === 0 ? "/" : `/${parts.join("/")}`;
		if (fileBrowserContainerId) {
			browseContainerFiles(fileBrowserContainerId, fileBrowserContainerName, parentPath);
		}
	}

	const startMut = useMutation((id: string) => dockerApi.startContainer(id), {
		onSuccess: () => containers.refetch(),
	});
	const stopMut = useMutation((id: string) => dockerApi.stopContainer(id), {
		onSuccess: () => containers.refetch(),
	});
	const restartMut = useMutation((id: string) => dockerApi.restartContainer(id), {
		onSuccess: () => containers.refetch(),
	});

	async function handleUpload(containerId: string, containerName: string) {
		const input = document.createElement("input");
		input.type = "file";
		input.multiple = true;
		input.onchange = async () => {
			const files = input.files;
			if (!files || files.length === 0) return;
			uploadingContainer = containerId;
			try {
				const formData = new FormData();
				for (let i = 0; i < files.length; i++) {
					formData.append("files", files[i]);
				}
				const res = await fetch(`/api/v1/docker/containers/${containerId}/upload`, {
					method: "POST",
					credentials: "include",
					body: formData,
				});
				if (!res.ok) {
					const body = await res.json().catch(() => ({}));
					throw new Error(body.detail || res.statusText);
				}
				showToast(true, `Uploaded ${files.length} file(s) to ${containerName}`);
			} catch (err) {
				showToast(false, `Upload failed: ${err instanceof Error ? err.message : "Unknown error"}`);
			} finally {
				uploadingContainer = null;
			}
		};
		input.click();
	}

	function showLogs(containerId: string) {
		selectedContainer = containerId;
		containerLogs = [];
		connectLogStream(containerId);
	}

	function connectLogStream(containerId: string) {
		if (ws && (ws.readyState === WebSocket.CONNECTING || ws.readyState === WebSocket.OPEN)) {
			ws.close();
		}

		logsStatus = "connecting";
		const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
		const url = `${protocol}//${window.location.host}/ws/docker-container-logs?containerId=${encodeURIComponent(containerId)}&tail=200&follow=true`;
		ws = new WebSocket(url);

		ws.onopen = () => {
			logsStatus = "connected";
		};

		ws.onmessage = (event) => {
			const line = typeof event.data === "string" ? event.data : String(event.data);
			// Strip ANSI escape sequences for clean display
			const clean = line.replace(/\x1b\[[0-9;]*m/g, "");
			containerLogs = [...containerLogs.slice(-(2000 - 1)), clean];
			if (autoScroll) {
				requestAnimationFrame(() => {
					if (logContainer) logContainer.scrollTop = logContainer.scrollHeight;
				});
			}
		};

		ws.onclose = () => {
			logsStatus = "disconnected";
		};

		ws.onerror = () => {
			logsStatus = "disconnected";
		};
	}

	function closeLogStream() {
		ws?.close();
		ws = null;
		logsStatus = "disconnected";
		selectedContainer = null;
		containerLogs = [];
	}

	function reconnectLogStream() {
		if (selectedContainer) {
			containerLogs = [];
			connectLogStream(selectedContainer);
		}
	}

	function clearLogs() {
		containerLogs = [];
	}

	function handleScroll() {
		if (!logContainer) return;
		const atBottom =
			logContainer.scrollHeight - logContainer.scrollTop - logContainer.clientHeight < 40;
		autoScroll = atBottom;
	}

	// ── DataTable columns for containers ──
	const containerColumns = $derived<ColumnDef<any, any>[]>([
		{
			accessorKey: "Names",
			header: "Name",
			cell: ({ row }: any) => row.original.Names?.[0]?.replace(/^\//, "") ?? "-",
		},
		{
			accessorKey: "Image",
			header: "Image",
		},
		{
			accessorKey: "State",
			header: "State",
			cell: ({ row }: any) => row.original.State,
		},
		{
			accessorKey: "Status",
			header: "Status",
		},
		{
			id: "Ports",
			header: "Ports",
			cell: ({ row }: any) => {
				const ports = row.original.Ports?.filter((p: any) => p.PublicPort).map((p: any) => `${p.PublicPort}:${p.PrivatePort}`).join(", ");
				return ports || "-";
			},
		},
		{
			id: "actions",
			header: "Actions",
			cell: ({ row }: any) => renderSnippet(containerActionsSnippet, { c: row.original }),
		},
	]);
</script>

{#snippet containerActionsSnippet({ c }: { c: any })}
	<div class="flex items-center gap-1">
		<Button variant="ghost" size="sm" onclick={() => showLogs(c.Id)} title="Logs">
			📋
		</Button>
		{#if c.State === "running"}
			<Button variant="ghost" size="sm" onclick={() => { terminalContainerId = c.Id; terminalContainerName = c.Names?.[0]?.replace(/^\//, "") ?? "Container"; }} title="Terminal">
				<Terminal class="size-4" />
			</Button>
			<Button variant="ghost" size="sm" onclick={() => stopMut.mutate(c.Id)} title="Stop">⏹</Button>
			<Button variant="ghost" size="sm" onclick={() => restartMut.mutate(c.Id)} title="Restart">🔄</Button>
			<Button variant="ghost" size="sm" onclick={() => handleUpload(c.Id, c.Names?.[0]?.replace(/^\//, "") ?? "Container")} title="Upload" disabled={uploadingContainer === c.Id}>
				<Upload class="size-4" />
			</Button>
			<Button variant="ghost" size="sm" onclick={() => { activeTab = "files"; browseContainerFiles(c.Id, c.Names?.[0]?.replace(/^\//, "") ?? "Container"); }} title="Browse Files">
				<FolderOpen class="size-4" />
			</Button>
		{:else}
			<Button variant="ghost" size="sm" onclick={() => startMut.mutate(c.Id)} title="Start">▶</Button>
		{/if}
	</div>
{/snippet}

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<!-- Header -->
			<div class="flex items-center gap-3">
				<Container class="size-5 text-muted-foreground" />
				<h1 class="text-3xl font-semibold tracking-tight">Docker</h1>
			</div>

			<!-- Tabs -->
			<div class="flex gap-1 border-b">
				{#each tabs as tab (tab.id)}
					{@const Icon = tab.icon}
					<button
						class="flex items-center gap-2 px-4 py-2.5 text-sm font-medium border-b-2 transition-colors {activeTab === tab.id
							? "border-foreground text-foreground"
							: "border-transparent text-muted-foreground hover:text-foreground hover:border-muted-foreground/40"}"
						onclick={() => (activeTab = tab.id)}
					>
						<Icon class="size-4" />
						{tab.label}
					</button>
				{/each}
			</div>

			<!-- Tab content -->
			<div class="flex-1 overflow-auto">
				{#if activeTab === "containers"}
					{#if containers.error}
						<div class="flex flex-col items-center justify-center gap-3 py-20 text-center">
							<AlertCircle class="size-8 text-red-500 opacity-60" />
							<span class="text-sm text-muted-foreground">{containers.error}</span>
							<Button variant="outline" size="sm" onclick={() => containers.refetch()}>Retry</Button>
						</div>
					{:else}
						<DataTable
							columns={containerColumns}
							data={containers.data ?? []}
							searchKeys={["Names", "Image"]}
							pageSize={10}
							searchable
							searchPlaceholder="Search containers..."
							loading={containers.isLoading}
							emptyMessage="No containers found."
						/>
					{/if}

				{:else if activeTab === "images"}
					{#if images.isLoading}
						<div class="rounded-xl border">
							<table class="w-full text-sm">
								<thead><tr class="border-b bg-muted/30"><th class="text-left font-medium px-4 py-3 text-muted-foreground">Tags</th><th class="text-right font-medium px-4 py-3 text-muted-foreground">Size</th></tr></thead>
								<tbody class="divide-y">{#each Array(5) as _}<tr><td class="px-4 py-3"><Skeleton class="h-4 w-32 rounded" /></td><td class="px-4 py-3 text-right"><Skeleton class="h-4 w-16 rounded ml-auto" /></td></tr>{/each}</tbody>
							</table>
						</div>
					{:else if (images.data ?? []).length === 0}
						<div class="flex flex-col items-center justify-center gap-3 py-20 text-center text-sm text-muted-foreground">
							<Box class="size-8 opacity-40" />
							<span>No images found.</span>
						</div>
					{:else}
						<div class="rounded-xl border">
							<table class="w-full text-sm">
								<thead>
									<tr class="border-b bg-muted/30">
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Tags</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground hidden md:table-cell">ID</th>
										<th class="text-right font-medium px-4 py-3 text-muted-foreground">Size</th>
									</tr>
								</thead>
								<tbody class="divide-y">
									{#each images.data ?? [] as img (img.Id)}
										<tr class="hover:bg-muted/40 transition-colors">
											<td class="px-4 py-3 font-mono text-xs">{img.RepoTags?.join(", ") ?? "<none>"}</td>
											<td class="px-4 py-3 text-muted-foreground font-mono text-xs hidden md:table-cell">{img.Id.slice(0, 19)}</td>
											<td class="px-4 py-3 text-right tabular-nums">{formatSize(img.Size)}</td>
										</tr>
									{/each}
								</tbody>
							</table>
						</div>
					{/if}

				{:else if activeTab === "networks"}
					{#if networks.isLoading}
						<div class="rounded-xl border">
							<table class="w-full text-sm">
								<thead><tr class="border-b bg-muted/30"><th class="text-left font-medium px-4 py-3 text-muted-foreground">Name</th><th class="text-left font-medium px-4 py-3 text-muted-foreground">Driver</th><th class="text-left font-medium px-4 py-3 text-muted-foreground">Scope</th></tr></thead>
								<tbody class="divide-y">{#each Array(4) as _}<tr><td class="px-4 py-3"><Skeleton class="h-4 w-32 rounded" /></td><td class="px-4 py-3"><Skeleton class="h-4 w-16 rounded" /></td><td class="px-4 py-3"><Skeleton class="h-4 w-12 rounded" /></td></tr>{/each}</tbody>
							</table>
						</div>
					{:else if (networks.data ?? []).length === 0}
						<div class="flex flex-col items-center justify-center gap-3 py-20 text-center text-sm text-muted-foreground">
							<Network class="size-8 opacity-40" />
							<span>No networks found.</span>
						</div>
					{:else}
						<div class="rounded-xl border">
							<table class="w-full text-sm">
								<thead>
									<tr class="border-b bg-muted/30">
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Name</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Driver</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground hidden sm:table-cell">Scope</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Attachable</th>
									</tr>
								</thead>
								<tbody class="divide-y">
									{#each networks.data ?? [] as net (net.Id)}
										<tr class="hover:bg-muted/40 transition-colors">
											<td class="px-4 py-3 font-medium">{net.Name}</td>
											<td class="px-4 py-3"><span class="font-mono text-xs bg-muted px-1.5 py-0.5 rounded">{net.Driver}</span></td>
											<td class="px-4 py-3 text-muted-foreground hidden sm:table-cell">{net.Scope}</td>
											<td class="px-4 py-3">
												{#if net.Attachable}
													<span class="text-emerald-600 text-xs font-medium">Yes</span>
												{:else}
													<span class="text-muted-foreground text-xs">No</span>
												{/if}
											</td>
										</tr>
									{/each}
								</tbody>
							</table>
						</div>
					{/if}

				{:else if activeTab === "volumes"}
					{#if volumes.isLoading}
						<div class="rounded-xl border">
							<table class="w-full text-sm">
								<thead><tr class="border-b bg-muted/30"><th class="text-left font-medium px-4 py-3 text-muted-foreground">Name</th><th class="text-left font-medium px-4 py-3 text-muted-foreground">Driver</th></tr></thead>
								<tbody class="divide-y">{#each Array(4) as _}<tr><td class="px-4 py-3"><Skeleton class="h-4 w-32 rounded" /></td><td class="px-4 py-3"><Skeleton class="h-4 w-16 rounded" /></td></tr>{/each}</tbody>
							</table>
						</div>
					{:else if (volumes.data ?? []).length === 0}
						<div class="flex flex-col items-center justify-center gap-3 py-20 text-center text-sm text-muted-foreground">
							<HardDrive class="size-8 opacity-40" />
							<span>No volumes found.</span>
						</div>
					{:else}
						<div class="rounded-xl border">
							<table class="w-full text-sm">
								<thead>
									<tr class="border-b bg-muted/30">
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Name</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Driver</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground hidden md:table-cell">Mountpoint</th>
									</tr>
								</thead>
								<tbody class="divide-y">
									{#each volumes.data ?? [] as vol (vol.Name)}
										<tr class="hover:bg-muted/40 transition-colors">
											<td class="px-4 py-3 font-medium">{vol.Name}</td>
											<td class="px-4 py-3"><span class="font-mono text-xs bg-muted px-1.5 py-0.5 rounded">{vol.Driver}</span></td>
											<td class="px-4 py-3 text-muted-foreground font-mono text-xs hidden md:table-cell truncate max-w-[320px]">{vol.Mountpoint}</td>
										</tr>
									{/each}
								</tbody>
							</table>
						</div>
					{/if}
					{:else if activeTab === "files"}
						{#if !fileBrowserContainerId}
							<div class="flex flex-col items-center justify-center gap-4 py-20 text-center">
								<FolderOpen class="size-8 opacity-40" />
								<div>
									<p class="text-sm font-medium">No container selected</p>
									<p class="text-xs text-muted-foreground mt-1">
										Select a running container from the Containers tab to browse its files.
									</p>
								</div>
							</div>
						{:else}
							<div class="flex items-center gap-2 mb-4">
								<button
									class="inline-flex items-center gap-1 px-2 py-1 text-xs text-muted-foreground hover:text-foreground rounded hover:bg-muted transition-colors"
									onclick={() => (fileBrowserContainerId = null)}
								>
									All Containers
								</button>
								<ChevronRight class="size-3 text-muted-foreground" />
								<span class="text-sm font-medium">{fileBrowserContainerName}</span>
							</div>
							<div class="flex items-center gap-1 mb-3 text-sm">
								<button
									class="px-2 py-1 text-xs font-mono text-muted-foreground hover:text-foreground rounded hover:bg-muted transition-colors"
									onclick={() => navigateUp()}
									disabled={fileBrowserPath === "/"}
								>
									..
								</button>
								<span class="text-xs font-mono text-muted-foreground">{fileBrowserPath}</span>
							</div>
							{#if fileBrowserLoading}
								<div class="rounded-xl border">
									<table class="w-full text-sm">
										<thead><tr class="border-b bg-muted/30"><th class="text-left font-medium px-4 py-3 text-muted-foreground">Path</th><th class="text-left font-medium px-4 py-3 text-muted-foreground">Type</th></tr></thead>
										<tbody class="divide-y">{#each Array(6) as _}<tr><td class="px-4 py-3"><Skeleton class="h-4 w-40 rounded" /></td><td class="px-4 py-3"><Skeleton class="h-4 w-12 rounded" /></td></tr>{/each}</tbody>
									</table>
								</div>
							{:else if fileBrowserError}
								<div class="flex flex-col items-center justify-center gap-3 py-16 text-center">
									<AlertCircle class="size-8 text-red-500 opacity-60" />
									<span class="text-sm text-muted-foreground">{fileBrowserError}</span>
									<p class="text-xs text-muted-foreground max-w-md">
										File browsing requires the container exec API (docker exec ls).
										Ensure the container is running and the API endpoint is available.
									</p>
									<Button variant="outline" size="sm" onclick={() => browseContainerFiles(fileBrowserContainerId!, fileBrowserContainerName)}>
										Retry
									</Button>
								</div>
							{:else if fileBrowserEntries.length === 0}
								<div class="flex flex-col items-center justify-center gap-3 py-16 text-center text-sm text-muted-foreground">
									<FolderOpen class="size-8 opacity-40" />
									<span>Empty directory or no files found.</span>
								</div>
							{:else}
								<div class="rounded-xl border">
									<table class="w-full text-sm">
										<thead>
											<tr class="border-b bg-muted/30">
												<th class="text-left font-medium px-4 py-3 text-muted-foreground">Path</th>
												<th class="text-left font-medium px-4 py-3 text-muted-foreground">Type</th>
												<th class="text-right font-medium px-4 py-3 text-muted-foreground hidden sm:table-cell">Size</th>
											</tr>
										</thead>
										<tbody class="divide-y">
											{#each fileBrowserEntries as entry (entry.path)}
												<tr class="hover:bg-muted/40 transition-colors">
													<td class="px-4 py-3">
														{#if entry.type === "dir"}
															<button
																class="inline-flex items-center gap-2 text-sm font-mono text-blue-600 dark:text-blue-400 hover:underline"
																onclick={() => navigateToDir(entry.path.split("/").pop()!)}
															>
																<FolderOpen class="size-4 shrink-0" />
																{entry.path.split("/").pop() ?? entry.path}
															</button>
														{:else}
															<span class="inline-flex items-center gap-2 text-sm font-mono text-muted-foreground">
																<File class="size-4 shrink-0" />
																{entry.path.split("/").pop() ?? entry.path}
															</span>
														{/if}
													</td>
													<td class="px-4 py-3">
														{#if entry.type === "dir"}
															<span class="inline-flex items-center gap-1 text-xs text-muted-foreground">
																<FolderOpen class="size-3" />
																Directory
															</span>
														{:else}
															<span class="inline-flex items-center gap-1 text-xs text-muted-foreground">
																<File class="size-3" />
																File
															</span>
														{/if}
													</td>
													<td class="px-4 py-3 text-right text-xs text-muted-foreground font-mono hidden sm:table-cell">
														{entry.size != null ? (entry.size < 1024 ? `${entry.size} B` : entry.size < 1024 * 1024 ? `${(entry.size / 1024).toFixed(1)} KB` : `${(entry.size / (1024 * 1024)).toFixed(1)} MB`) : "-"}
													</td>
												</tr>
											{/each}
										</tbody>
									</table>
								</div>
							{/if}
						{/if}
					{/if}
				</div>
		</div>
	</Card>
</div>

<!-- Container Logs Dialog (WebSocket-powered) -->
{#if selectedContainer}
	<div class="fixed inset-0 z-50 flex items-center justify-center bg-black/50" onclick={closeLogStream}>
		<div class="bg-background rounded-xl shadow-lg border w-[90vw] max-w-4xl max-h-[80vh] flex flex-col" onclick={(e) => e.stopPropagation()}>
			<div class="flex items-center justify-between p-4 border-b">
				<div class="flex items-center gap-2">
					<h3 class="text-sm font-semibold">Container Logs</h3>
					<span
						class="size-2 rounded-full {logsStatus === 'connected'
							? 'bg-green-500'
							: logsStatus === 'connecting'
								? 'bg-yellow-500 animate-pulse'
								: 'bg-red-500'}"
						aria-hidden="true"
					></span>
					<span class="text-xs text-muted-foreground capitalize">{logsStatus}</span>
				</div>
				<div class="flex items-center gap-2">
					<button class="inline-flex items-center justify-center rounded-md text-xs px-2 py-1 hover:bg-muted" onclick={clearLogs}>Clear</button>
					{#if logsStatus === "disconnected"}
						<button class="inline-flex items-center justify-center rounded-md text-xs px-2 py-1 hover:bg-muted" onclick={reconnectLogStream}>Reconnect</button>
					{/if}
					<button class="inline-flex items-center justify-center rounded-md size-6 hover:bg-muted" onclick={closeLogStream}>x</button>
				</div>
			</div>
			<div
				bind:this={logContainer}
				onscroll={handleScroll}
				class="flex-1 overflow-auto p-4"
			>
				{#if containerLogs.length === 0}
					<div class="text-muted-foreground text-sm italic">
						{logsStatus === "connecting" ? "Connecting to container log stream..." : "Waiting for logs..."}
					</div>
				{:else}
					<pre class="text-xs font-mono whitespace-pre-wrap break-words text-muted-foreground leading-relaxed">{containerLogs.join("\n")}</pre>
					{#if !autoScroll}
						<button
							onclick={() => {
								autoScroll = true;
								requestAnimationFrame(() => {
									if (logContainer) logContainer.scrollTop = logContainer.scrollHeight;
								});
							}}
							class="fixed bottom-4 right-4 rounded-full bg-zinc-800 border border-zinc-700 px-3 py-1.5 text-xs text-zinc-300 hover:text-zinc-100 hover:bg-zinc-700 transition-colors shadow-lg"
						>
							Scroll to bottom
						</button>
					{/if}
				{/if}
			</div>
		</div>
	</div>
{/if}

<!-- Container Terminal Dialog -->
<Dialog open={terminalContainerId !== null} onOpenChange={(v) => { if (!v) terminalContainerId = null; }}>
	<DialogContent class="max-w-4xl max-h-[80vh]">
		<DialogHeader>
			<DialogTitle>Terminal: {terminalContainerName}</DialogTitle>
		</DialogHeader>
		{#if terminalContainerId}
			{@const wsProto = typeof window !== 'undefined' && window.location.protocol === 'https:' ? 'wss:' : 'ws:'}
			<TerminalComponent wsUrl={`${wsProto}//${window.location.host}/ws/docker-container-terminal/${terminalContainerId}`} />
		{/if}
	</DialogContent>
</Dialog>

<!-- Toast Notification -->
{#if toast}
	<div class="fixed bottom-4 right-4 z-50 flex items-center gap-2 px-4 py-3 rounded-lg shadow-lg border {toast.ok ? 'bg-emerald-50 border-emerald-200 text-emerald-700 dark:bg-emerald-950 dark:border-emerald-800 dark:text-emerald-300' : 'bg-red-50 border-red-200 text-red-700 dark:bg-red-950 dark:border-red-800 dark:text-red-300'}">
		{#if toast.ok}
			<CheckCircle2 class="size-4" />
		{:else}
			<XCircle class="size-4" />
		{/if}
		<span class="text-sm font-medium">{toast.message}</span>
		<Button variant="ghost" size="icon" class="size-6 ml-2" onclick={() => toast = null}>
			<X class="size-3" />
		</Button>
	</div>
{/if}
