<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Container, Box, Network, HardDrive, AlertCircle, Terminal, Activity, Layers, ShieldCheck, Copy, Check, FolderOpen, Trash2, Search, FileUp, Bot } from "lucide-svelte";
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
	import { dockerApi, aiApi } from "$lib/api/client";

	const tabs = [
		{ id: "containers", label: "Containers", icon: Container },
		{ id: "images", label: "Images", icon: Box },
		{ id: "networks", label: "Networks", icon: Network },
		{ id: "volumes", label: "Volumes", icon: HardDrive },
		{ id: "events", label: "Events", icon: Activity },
		{ id: "disk-usage", label: "Disk Usage", icon: Layers },
		{ id: "health", label: "Health", icon: ShieldCheck },
	] as const;

	type TabId = (typeof tabs)[number]["id"];

	let activeTab = $state<TabId>("containers");

	const containers = useQuery(() => dockerApi.containers(), 10_000);
	const images = useQuery(() => dockerApi.images());
	const networks = useQuery(() => dockerApi.networks());
	const volumes = useQuery(() => dockerApi.volumes());
	// plan task 5 — Events / Disk Usage / Health tabs
	let hideHealthChecks = $state(true);
	const events = useQuery(() => dockerApi.events(300, 200, hideHealthChecks), 15_000);
	const diskUsage = useQuery(() => dockerApi.diskUsage());
	const health = useQuery(() => dockerApi.health(), 30_000);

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

	const startMut = useMutation((id: string) => dockerApi.startContainer(id), {
		onSuccess: () => containers.refetch(),
	});
	const stopMut = useMutation((id: string) => dockerApi.stopContainer(id), {
		onSuccess: () => containers.refetch(),
	});
	const restartMut = useMutation((id: string) => dockerApi.restartContainer(id), {
		onSuccess: () => containers.refetch(),
	});

	// plan task 15 — inspect / copy-id / remove / file explorer / AI logs
	let inspectId = $state<string | null>(null);
	let inspectName = $state("");
	let inspectData = $state<Record<string, unknown> | null>(null);
	let inspectLoading = $state(false);
	async function openInspect(id: string, name: string) {
		inspectId = id;
		inspectName = name;
		inspectLoading = true;
		inspectData = null;
		try {
			inspectData = await dockerApi.inspect(id);
		} catch (e) {
			console.error("Inspect failed", e);
		} finally {
			inspectLoading = false;
		}
	}

	let copiedId = $state<string | null>(null);
	async function copyId(id: string) {
		try {
			await navigator.clipboard.writeText(id);
			copiedId = id;
			setTimeout(() => (copiedId = null), 2000);
		} catch (e) {
			console.error("Copy failed", e);
		}
	}

	let removingId = $state<string | null>(null);
	let removingName = $state("");
	const removeMut = useMutation((id: string) => dockerApi.removeContainer(id), {
		onSuccess: () => {
			removingId = null;
			containers.refetch();
		},
	});

	// File explorer
	let filesId = $state<string | null>(null);
	let filesName = $state("");
	let filesPath = $state("/");
	let filesListing = $state<string>("");
	let filesLoading = $state(false);
	let filesError = $state<string | null>(null);
	let fileEditPath = $state<string | null>(null);
	let fileEditContent = $state("");
	let fileEditSaving = $state(false);
	async function openFiles(id: string, name: string) {
		filesId = id;
		filesName = name;
		filesPath = "/";
		fileEditPath = null;
		await loadListing("/");
	}
	async function loadListing(path: string) {
		filesLoading = true;
		filesError = null;
		try {
			const result = await dockerApi.files(filesId ?? "", path);
			filesListing = result.stdout;
			filesPath = path;
		} catch (e) {
			filesError = e instanceof Error ? e.message : String(e);
		} finally {
			filesLoading = false;
		}
	}
	function joinPath(base: string, entry: string): string {
		const clean = entry.split(" ").slice(-1)[0]?.replace(/\/+$/, "") ?? "";
		return base.endsWith("/") ? `${base}${clean}` : `${base}/${clean}`;
	}
	function parentPath(path: string): string {
		const parts = path.split("/").filter(Boolean);
		parts.pop();
		return `/${parts.join("/")}`;
	}
	async function openFile(entry: string) {
		const target = joinPath(filesPath, entry);
		try {
			const result = await dockerApi.fileRead(filesId ?? "", target);
			fileEditPath = target;
			fileEditContent = result.content;
		} catch (e) {
			filesError = e instanceof Error ? e.message : String(e);
		}
	}
	async function saveFile() {
		if (!filesId || !fileEditPath) return;
		fileEditSaving = true;
		try {
			await dockerApi.fileWrite(filesId, fileEditPath, fileEditContent);
			await loadListing(filesPath);
		} catch (e) {
			filesError = e instanceof Error ? e.message : String(e);
		} finally {
			fileEditSaving = false;
		}
	}
	async function deleteFile(entry: string) {
		const target = joinPath(filesPath, entry);
		try {
			await dockerApi.fileDelete(filesId ?? "", target);
			await loadListing(filesPath);
		} catch (e) {
			filesError = e instanceof Error ? e.message : String(e);
		}
	}
	async function uploadFile(input: HTMLInputElement) {
		const file = input.files?.[0];
		if (!file || !filesId) return;
		try {
			await dockerApi.uploadFile(filesId, joinPath(filesPath, file.name), file);
			await loadListing(filesPath);
		} catch (e) {
			filesError = e instanceof Error ? e.message : String(e);
		} finally {
			input.value = "";
		}
	}

	// AI analyze-logs (proxy-domains task 11)
	let aiOpen = $state(false);
	let aiSummary = $state<string | null>(null);
	let aiLoading = $state(false);
	let aiError = $state<string | null>(null);
	async function analyzeLogs() {
		aiOpen = true;
		aiLoading = true;
		aiSummary = null;
		aiError = null;
		try {
			const result = await aiApi.analyzeLogs({
				logs: containerLogs.join("\n"),
				log_type: "runtime",
			});
			aiSummary = result.summary;
		} catch (e) {
			aiError = e instanceof Error ? e.message : String(e);
		} finally {
			aiLoading = false;
		}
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
</script>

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
					{#if containers.isLoading}
						<div class="rounded-xl border">
							<table class="w-full text-sm">
								<thead>
									<tr class="border-b bg-muted/30">
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Name</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Image</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">State</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Status</th>
									</tr>
								</thead>
								<tbody class="divide-y">
									{#each Array(5) as _}
										<tr><td class="px-4 py-3"><Skeleton class="h-4 w-28 rounded" /></td><td class="px-4 py-3"><Skeleton class="h-4 w-36 rounded" /></td><td class="px-4 py-3"><Skeleton class="h-4 w-16 rounded" /></td><td class="px-4 py-3"><Skeleton class="h-4 w-20 rounded" /></td></tr>
									{/each}
								</tbody>
							</table>
						</div>
					{:else if containers.error}
						<div class="flex flex-col items-center justify-center gap-3 py-20 text-center">
							<AlertCircle class="size-8 text-red-500 opacity-60" />
							<span class="text-sm text-muted-foreground">{containers.error}</span>
							<Button variant="outline" size="sm" onclick={() => containers.refetch()}>Retry</Button>
						</div>
					{:else if (containers.data ?? []).length === 0}
						<div class="flex flex-col items-center justify-center gap-3 py-20 text-center text-sm text-muted-foreground">
							<Container class="size-8 opacity-40" />
							<span>No containers found.</span>
						</div>
					{:else}
						<div class="rounded-xl border">
							<table class="w-full text-sm">
								<thead>
									<tr class="border-b bg-muted/30">
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Name</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Image</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">State</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Status</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground hidden xl:table-cell">Ports</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Actions</th>
									</tr>
								</thead>
								<tbody class="divide-y">
									{#each containers.data ?? [] as c (c.Id)}
										<tr class="hover:bg-muted/40 transition-colors">
											<td class="px-4 py-3 font-medium">{c.Names?.[0]?.replace(/^\//, "") ?? "-"}</td>
											<td class="px-4 py-3 text-muted-foreground font-mono text-xs">{c.Image}</td>
											<td class="px-4 py-3">
												<span class="inline-flex items-center gap-1.5">
													<span class="size-2 rounded-full {statusDot[c.State] ?? statusDot.created}" aria-hidden="true"></span>
													{c.State}
												</span>
											</td>
											<td class="px-4 py-3 text-muted-foreground text-xs">{c.Status}</td>
											<td class="px-4 py-3 text-muted-foreground font-mono text-xs hidden xl:table-cell">
												{c.Ports?.filter(p => p.PublicPort).map(p => `${p.PublicPort}:${p.PrivatePort}`).join(", ") || "-"}
											</td>
											<td class="px-4 py-3">
												<div class="flex items-center gap-1">
													<Button variant="ghost" size="sm" onclick={() => showLogs(c.Id)} title="Logs">
														📋
													</Button>
													<Button variant="ghost" size="sm" onclick={() => copyId(c.Id)} title="Copy ID" aria-label="Copy container ID">
														{#if copiedId === c.Id}
															<Check class="size-4 text-emerald-500" />
														{:else}
															<Copy class="size-4" />
														{/if}
													</Button>
													<Button variant="ghost" size="sm" onclick={() => openInspect(c.Id, c.Names?.[0]?.replace(/^\//, "") ?? c.Id.slice(0, 12))} title="Inspect" aria-label="Inspect container">
														<Search class="size-4" />
													</Button>
													{#if c.State === "running"}
														<Button variant="ghost" size="sm" onclick={() => openFiles(c.Id, c.Names?.[0]?.replace(/^\//, "") ?? c.Id.slice(0, 12))} title="Files" aria-label="Explore files">
															<FolderOpen class="size-4" />
														</Button>
													{/if}
													{#if c.State === "running"}
														<Button variant="ghost" size="sm" onclick={() => { terminalContainerId = c.Id; terminalContainerName = c.Names?.[0]?.replace(/^\//, "") ?? "Container"; }} title="Terminal">
															<Terminal class="size-4" />
														</Button>
														<Button variant="ghost" size="sm" onclick={() => stopMut.mutate(c.Id)} title="Stop">⏹</Button>
														<Button variant="ghost" size="sm" onclick={() => restartMut.mutate(c.Id)} title="Restart">🔄</Button>
													{:else}
														<Button variant="ghost" size="sm" onclick={() => startMut.mutate(c.Id)} title="Start">▶</Button>
													{/if}
													<Button variant="ghost" size="sm" onclick={() => { removingId = c.Id; removingName = c.Names?.[0]?.replace(/^\//, "") ?? c.Id.slice(0, 12); }} title="Remove" aria-label="Remove container">
														<Trash2 class="size-4 text-destructive" />
													</Button>
												</div>
											</td>
										</tr>
									{/each}
								</tbody>
							</table>
						</div>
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

				{:else if activeTab === "events"}
					<label class="flex items-center gap-2 mb-3 text-sm">
						<input
							type="checkbox"
							class="accent-primary"
							bind:checked={hideHealthChecks}
							onchange={() => void events.refetch()}
						/>
						Hide health checks
					</label>
					{#if events.isLoading}
						<div class="animate-pulse flex flex-col gap-2">
							{#each Array(6) as _}
								<div class="h-10 bg-muted rounded-lg"></div>
							{/each}
						</div>
					{:else if events.error}
						<div class="flex flex-col items-center justify-center gap-3 py-20 text-center">
							<AlertCircle class="size-8 text-red-500 opacity-60" />
							<span class="text-sm text-muted-foreground">{events.error}</span>
						</div>
					{:else if (events.data?.events ?? []).length === 0}
						<div class="flex flex-col items-center justify-center gap-3 py-20 text-center text-sm text-muted-foreground">
							<Activity class="size-8 opacity-40" />
							<span>No docker events in the last 5 minutes.</span>
						</div>
					{:else}
						<p class="text-xs text-muted-foreground mb-3">Last 5 minutes — auto-refreshing every 15s ({events.data?.count ?? 0} events).</p>
						<div class="rounded-xl border overflow-hidden">
							<table class="w-full text-sm">
								<thead>
									<tr class="border-b bg-muted/30">
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Time</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Type</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Action</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Actor</th>
									</tr>
								</thead>
								<tbody class="divide-y">
									{#each events.data?.events ?? [] as evt, i (i)}
										<tr class="hover:bg-muted/40 transition-colors">
											<td class="px-4 py-2.5 text-muted-foreground font-mono text-xs">
												{evt.timeNano ? new Date(Number(evt.timeNano) / 1_000_000).toLocaleTimeString() : "-"}
											</td>
											<td class="px-4 py-2.5 font-mono text-xs">{evt.Type ?? "-"}</td>
											<td class="px-4 py-2.5"><span class="text-xs px-2 py-0.5 rounded-full bg-blue-100 text-blue-700">{evt.Action ?? "-"}</span></td>
											<td class="px-4 py-2.5 text-muted-foreground font-mono text-xs truncate max-w-[280px]">{((evt.Actor as { Attributes?: Record<string, string>; ID?: string } | undefined)?.Attributes?.name) ?? (evt.Actor as { ID?: string } | undefined)?.ID ?? "-"}</td>
										</tr>
									{/each}
								</tbody>
							</table>
						</div>
					{/if}

				{:else if activeTab === "disk-usage"}
					{#if diskUsage.isLoading}
						<div class="animate-pulse flex flex-col gap-2">
							{#each Array(4) as _}
								<div class="h-12 bg-muted rounded-lg"></div>
							{/each}
						</div>
					{:else if diskUsage.data}
						{@const du = diskUsage.data as {
							LayersSize?: number;
							Images?: unknown[];
							Containers?: { Id?: string; Names?: string; Image?: string; SizeRw?: number; SizeRootFs?: number }[];
							Volumes?: { Name?: string; UsageData?: { Size?: number } }[];
							BuildCache?: unknown[];
						}}
						<div class="grid grid-cols-2 sm:grid-cols-4 gap-4 mb-6">
							<div class="rounded-xl border p-4 flex flex-col gap-1">
								<span class="text-xs uppercase tracking-wider text-muted-foreground">Images</span>
								<span class="text-2xl font-semibold tabular-nums">{du.Images?.length ?? 0}</span>
							</div>
							<div class="rounded-xl border p-4 flex flex-col gap-1">
								<span class="text-xs uppercase tracking-wider text-muted-foreground">Containers</span>
								<span class="text-2xl font-semibold tabular-nums">{du.Containers?.length ?? 0}</span>
							</div>
							<div class="rounded-xl border p-4 flex flex-col gap-1">
								<span class="text-xs uppercase tracking-wider text-muted-foreground">Volumes</span>
								<span class="text-2xl font-semibold tabular-nums">{du.Volumes?.length ?? 0}</span>
							</div>
							<div class="rounded-xl border p-4 flex flex-col gap-1">
								<span class="text-xs uppercase tracking-wider text-muted-foreground">Build Cache</span>
								<span class="text-2xl font-semibold tabular-nums">{du.BuildCache?.length ?? 0}</span>
							</div>
						</div>
						<p class="text-sm text-muted-foreground mb-2">Layer data size: <span class="font-semibold text-foreground">{formatSize(du.LayersSize ?? 0)}</span></p>
						<div class="rounded-xl border overflow-hidden">
							<table class="w-full text-sm">
								<thead>
									<tr class="border-b bg-muted/30">
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Container</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Image</th>
										<th class="text-right font-medium px-4 py-3 text-muted-foreground">Size (RW)</th>
										<th class="text-right font-medium px-4 py-3 text-muted-foreground">Size (rootfs)</th>
									</tr>
								</thead>
								<tbody class="divide-y">
									{#each du.Containers ?? [] as c (c.Id ?? Math.random())}
										<tr class="hover:bg-muted/40 transition-colors">
											<td class="px-4 py-2.5 font-mono text-xs truncate max-w-[240px]">{c.Names ?? c.Id?.slice(0, 12) ?? "-"}</td>
											<td class="px-4 py-2.5 text-muted-foreground font-mono text-xs truncate max-w-[240px]">{c.Image ?? "-"}</td>
											<td class="px-4 py-2.5 text-right tabular-nums">{formatSize(c.SizeRw ?? 0)}</td>
											<td class="px-4 py-2.5 text-right tabular-nums">{formatSize(c.SizeRootFs ?? 0)}</td>
										</tr>
									{/each}
								</tbody>
							</table>
						</div>
					{:else}
						<div class="flex flex-col items-center justify-center gap-3 py-20 text-center text-sm text-muted-foreground">
							<Layers class="size-8 opacity-40" />
							<span>Disk usage unavailable.</span>
						</div>
					{/if}

				{:else if activeTab === "health"}
					{#if health.isLoading}
						<div class="animate-pulse flex flex-col gap-2 max-w-md">
							{#each Array(2) as _}
								<div class="h-16 bg-muted rounded-lg"></div>
							{/each}
						</div>
					{:else if health.data}
						<div class="flex flex-col gap-4 max-w-md">
							<div class="rounded-xl border p-5 flex items-center justify-between">
								<div class="flex flex-col">
									<span class="text-sm font-medium">Docker daemon</span>
									<span class="text-xs text-muted-foreground mt-0.5">Ping result from the local docker socket</span>
								</div>
								{#if health.data.healthy}
									<span class="text-xs px-2 py-1 rounded-full bg-emerald-100 text-emerald-700 font-medium">Healthy</span>
								{:else}
									<span class="text-xs px-2 py-1 rounded-full bg-red-100 text-red-700 font-medium">Unreachable</span>
								{/if}
							</div>
							<div class="rounded-xl border p-5 flex items-center justify-between">
								<div class="flex flex-col">
									<span class="text-sm font-medium">Daemon version</span>
									<span class="text-xs text-muted-foreground mt-0.5">Reported by the docker API</span>
								</div>
								<span class="text-sm font-mono">{health.data.version ?? "-"}</span>
							</div>
						</div>
					{:else}
						<div class="flex flex-col items-center justify-center gap-3 py-20 text-center text-sm text-muted-foreground">
							<ShieldCheck class="size-8 opacity-40" />
							<span>Health unavailable.</span>
						</div>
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
					<Button variant="ghost" size="xs" onclick={analyzeLogs} disabled={aiLoading}>
						<Bot class="size-3" />
						{aiLoading ? "Analyzing..." : "AI Analysis"}
					</Button>
					<Button variant="ghost" size="xs" onclick={clearLogs}>Clear</Button>
					{#if logsStatus === "disconnected"}
						<Button variant="ghost" size="xs" onclick={reconnectLogStream}>Reconnect</Button>
					{/if}
					<Button variant="ghost" size="icon-xs" aria-label="Close log stream" onclick={closeLogStream}>x</Button>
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
						<Button
							variant="secondary"
							onclick={() => {
								autoScroll = true;
								requestAnimationFrame(() => {
									if (logContainer) logContainer.scrollTop = logContainer.scrollHeight;
								});
							}}
							class="fixed bottom-4 right-4 h-auto rounded-full bg-zinc-800 border border-zinc-700 px-3 py-1.5 text-xs text-zinc-300 hover:text-zinc-100 hover:bg-zinc-700 dark:hover:bg-zinc-700 shadow-lg"
						>
							Scroll to bottom
						</Button>
					{/if}
				{/if}
			</div>
		</div>
	</div>
{/if}

<!-- Inspect Dialog (plan task 15) -->
<Dialog open={inspectId !== null} onOpenChange={(v) => { if (!v) inspectId = null; }}>
	<DialogContent class="max-w-3xl max-h-[80vh]">
		<DialogHeader>
			<DialogTitle>Inspect: {inspectName}</DialogTitle>
		</DialogHeader>
		{#if inspectLoading}
			<p class="text-sm text-muted-foreground py-8 text-center">Loading inspect data...</p>
		{:else if inspectData}
			{@const mounts = (inspectData.Mounts ?? []) as { Source?: string; Destination?: string; Type?: string }[]}
			{@const networks = Object.keys(((inspectData.NetworkSettings as Record<string, unknown> | undefined)?.Networks as Record<string, unknown> | undefined) ?? {})}
			<div class="flex flex-col gap-4 overflow-y-auto max-h-[60vh]">
				<div class="grid grid-cols-1 md:grid-cols-2 gap-4">
					<div class="rounded-lg border p-4">
						<h4 class="text-xs uppercase tracking-wider text-muted-foreground mb-2">Mounts</h4>
						{#if mounts.length === 0}
							<p class="text-sm text-muted-foreground">No mounts.</p>
						{:else}
							<ul class="flex flex-col gap-1.5">
								{#each mounts as m, i (i)}
									<li class="text-xs font-mono text-muted-foreground truncate">
										<span class="px-1 py-0.5 rounded bg-muted">{m.Type ?? "volume"}</span>
										{m.Source ?? "?"} → {m.Destination ?? "?"}
									</li>
								{/each}
							</ul>
						{/if}
					</div>
					<div class="rounded-lg border p-4">
						<h4 class="text-xs uppercase tracking-wider text-muted-foreground mb-2">Networks</h4>
						{#if networks.length === 0}
							<p class="text-sm text-muted-foreground">No networks.</p>
						{:else}
							<div class="flex flex-wrap gap-1.5">
								{#each networks as n (n)}
									<span class="text-xs px-2 py-0.5 rounded-full bg-blue-100 text-blue-700 font-mono">{n}</span>
								{/each}
							</div>
						{/if}
					</div>
				</div>
				<div class="rounded-lg border">
					<h4 class="text-xs uppercase tracking-wider text-muted-foreground px-4 pt-3 pb-2">Full inspect JSON</h4>
					<pre class="text-xs font-mono whitespace-pre-wrap break-words p-4 pt-0 max-h-[300px] overflow-y-auto text-muted-foreground">{JSON.stringify(inspectData, null, 2)}</pre>
				</div>
			</div>
		{:else}
			<p class="text-sm text-red-600 py-4 text-center">Failed to inspect container.</p>
		{/if}
	</DialogContent>
</Dialog>

<!-- Remove Container Confirm (plan task 15) -->
<Dialog open={removingId !== null} onOpenChange={(v) => { if (!v) removingId = null; }}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Remove Container</DialogTitle>
		</DialogHeader>
		<p class="text-sm text-muted-foreground py-2">
			Are you sure you want to remove "{removingName}"? The container will be deleted; volumes are kept.
		</p>
		<div class="flex justify-end gap-2 pt-2">
			<Button variant="outline" onclick={() => (removingId = null)}>Cancel</Button>
			<Button variant="destructive" onclick={() => removingId && removeMut.mutate(removingId)} disabled={removeMut.isPending}>
				{removeMut.isPending ? "Removing..." : "Remove"}
			</Button>
		</div>
	</DialogContent>
</Dialog>

<!-- File Explorer Dialog (plan task 15) -->
<Dialog open={filesId !== null} onOpenChange={(v) => { if (!v) filesId = null; }}>
	<DialogContent class="max-w-2xl max-h-[80vh]">
		<DialogHeader>
			<DialogTitle>Files: {filesName}</DialogTitle>
		</DialogHeader>
		<div class="flex items-center justify-between gap-2 pb-2">
			<div class="flex items-center gap-2 min-w-0">
				<Button variant="outline" size="sm" onclick={() => loadListing(parentPath(filesPath))} disabled={filesPath === "/" || filesLoading}>Up</Button>
				<code class="text-xs text-muted-foreground truncate">{filesPath}</code>
			</div>
			<label class="inline-flex items-center gap-1.5 text-xs cursor-pointer rounded-md border px-2 py-1 hover:bg-muted">
				<FileUp class="size-3.5" />
				Upload
				<input type="file" class="hidden" onchange={(e) => uploadFile(e.currentTarget)} />
			</label>
		</div>
		{#if filesError}
			<p class="text-xs text-red-600">{filesError}</p>
		{/if}
		{#if fileEditPath !== null}
			<div class="flex flex-col gap-2">
				<div class="flex items-center justify-between">
					<code class="text-xs text-muted-foreground truncate">{fileEditPath}</code>
					<div class="flex gap-2">
						<Button variant="outline" size="sm" onclick={() => (fileEditPath = null)}>Close</Button>
						<Button size="sm" onclick={saveFile} disabled={fileEditSaving}>
							{fileEditSaving ? "Saving..." : "Save"}
						</Button>
					</div>
				</div>
				<textarea
					class="dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 min-h-[240px] rounded-lg border bg-transparent px-2.5 py-1 text-xs font-mono w-full outline-none resize-y"
					bind:value={fileEditContent}
				></textarea>
			</div>
		{:else if filesLoading}
			<p class="text-sm text-muted-foreground py-8 text-center">Loading directory...</p>
		{:else}
			<pre class="text-xs font-mono whitespace-pre-wrap p-3 rounded-lg border bg-muted/30 max-h-[45vh] overflow-y-auto">{filesListing}</pre>
			<p class="text-xs text-muted-foreground">
				Directory entries render as raw <code>ls</code> output. Click a name below to open a file.
			</p>
			<div class="flex flex-col gap-1 max-h-[30vh] overflow-y-auto">
				{#each filesListing.split("\n").filter((l) => l.trim().length > 0) as entry, i (i)}
					{@const name = entry.split(" ").slice(-1)[0] ?? ""}
					<div class="flex items-center justify-between rounded-md px-2 py-1.5 hover:bg-muted/40">
						<Button variant="ghost" size="xs" class="font-mono truncate text-left h-auto px-1 py-0.5" title="Open {entry}" onclick={() => openFile(entry)}>{entry}</Button>
						<Button variant="ghost" size="xs" class="text-muted-foreground hover:text-destructive" onclick={() => deleteFile(entry)} aria-label="Delete {name}">Delete</Button>
					</div>
				{/each}
			</div>
		{/if}
	</DialogContent>
</Dialog>

<!-- AI Log Analysis Dialog (plan task 15) -->
<Dialog open={aiOpen} onOpenChange={(v) => (aiOpen = v)}>
	<DialogContent class="max-w-2xl">
		<DialogHeader>
			<DialogTitle>AI Log Analysis</DialogTitle>
		</DialogHeader>
		{#if aiLoading}
			<p class="text-sm text-muted-foreground py-8 text-center">Analyzing logs with the configured AI provider...</p>
		{:else if aiError}
			<p class="text-sm text-red-600">{aiError}</p>
		{:else if aiSummary}
			<p class="text-sm whitespace-pre-wrap leading-relaxed">{aiSummary}</p>
		{/if}
	</DialogContent>
</Dialog>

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
