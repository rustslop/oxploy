<script lang="ts">
	import { router, push } from "svelte-spa-router";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import {
		ArrowLeft,
		Play,
		Square,
		Rocket,
		Trash2,
		Save,
		Copy,
		ExternalLink,
		RefreshCw,
		Plus,
		Database,
	} from "lucide-svelte";
	import {
		Card,
		CardHeader,
		CardTitle,
		CardDescription,
		CardContent,
	} from "$lib/components/ui/card";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Badge } from "$lib/components/ui/badge";
	import { Label } from "$lib/components/ui/label";
	import { Textarea } from "$lib/components/ui/textarea";
	import {
		Dialog,
		DialogContent,
		DialogHeader,
		DialogTitle,
		DialogFooter,
		DialogDescription,
	} from "$lib/components/ui/dialog";
	import {
		databaseApis,
		backupApi,
		type DatabaseService,
		type DatabaseServiceType,
		type DatabaseInitScript,
		type Backup,
	} from "$lib/api/client";

	let { params }: { params: { projectId: string; envId: string; serviceId: string } } = $props();
	const projectId = $derived(params.projectId);
	const envId = $derived(params.envId);
	const serviceId = $derived(params.serviceId);

	const dbType = $derived.by(() => {
		const path = router.location;
		for (const type of ["postgres", "mysql", "mariadb", "mongo", "redis", "libsql"] as DatabaseServiceType[]) {
			if (path.includes(`/${type}/`)) return type;
		}
		return "postgres" as DatabaseServiceType;
	});

	const DB_LABELS: Record<DatabaseServiceType, { name: string; icon: string; defaultPort: number }> = {
		postgres: { name: "PostgreSQL", icon: "🐘", defaultPort: 5432 },
		mysql: { name: "MySQL", icon: "🐬", defaultPort: 3306 },
		mariadb: { name: "MariaDB", icon: "🦭", defaultPort: 3306 },
		mongo: { name: "MongoDB", icon: "🍃", defaultPort: 27017 },
		redis: { name: "Redis", icon: "🔴", defaultPort: 6379 },
		libsql: { name: "LibSQL", icon: "📄", defaultPort: 8080 },
	};

	let activeTab = $state("general");
	let showDeleteDialog = $state(false);
	let deleteConfirmInput = $state("");
	let envText = $state("");
	let externalPort = $state<string>("");

	const api = $derived(databaseApis[dbType]);
	const dbQuery = useQuery(() => api.get(serviceId));
	const db = $derived(dbQuery.data as DatabaseService | null);

	$effect(() => {
		if (db) {
			envText = "";
			externalPort = db.external_port?.toString() || "";
		}
	});

	// plan task 13 — DB Logs tab (tail/since/search) + Advanced tab (update/rebuild)
	let logTail = $state("200");
	let logSince = $state("");
	let logSearch = $state("");
	let logLines = $state<string[]>([]);
	let logsLoading = $state(false);
	let logsError = $state<string | null>(null);

	async function fetchLogs() {
		logsLoading = true;
		logsError = null;
		try {
			const since = logSince.trim() ? Math.floor(new Date(logSince).getTime() / 1000) : undefined;
			const result = await api.logs(serviceId, {
				tail: Number(logTail) || 200,
				since,
				search: logSearch.trim() || undefined,
			});
			// Backend returns a single joined string — split AFTER fetch.
			logLines = (result.logs ?? "").split("\n").filter((l: string) => l.length > 0);
		} catch (e) {
			logsError = e instanceof Error ? e.message : String(e);
		} finally {
			logsLoading = false;
		}
	}

	let advImage = $state("");
	let advCommand = $state("");
	let advArgs = $state("");
	let advMemoryLimit = $state("");
	let advDescription = $state("");
	// The engines whose image reads a config file, runs init scripts, or can be flushed.
	const HAS_CONFIG = $derived(["postgres", "mysql", "mariadb", "mongo", "redis"].includes(dbType));
	const HAS_INIT_SCRIPTS = $derived(["postgres", "mysql", "mariadb", "mongo"].includes(dbType));
	const CAN_FLUSH = $derived(dbType === "redis");
	let advConfig = $state("");
	let advInitScripts = $state<DatabaseInitScript[]>([]);
	$effect(() => {
		if (db) {
			advImage = db.docker_image || "";
			advDescription = db.description || "";
			advConfig = db.config ?? "";
			advInitScripts = (db.init_scripts ?? []).map((script) => ({ ...script }));
		}
	});
	const updateMut = useMutation(
		() =>
			api.update(serviceId, {
				docker_image: advImage.trim() || undefined,
				command: advCommand.trim() || undefined,
				// LibSQL has no stored args, and the API rejects unknown fields.
				args: dbType !== "libsql" && advArgs.trim() ? advArgs.trim().split(/\s+/) : undefined,
				// A blank config and an empty list put the engine's own back.
				config: HAS_CONFIG ? advConfig : undefined,
				init_scripts: HAS_INIT_SCRIPTS ? advInitScripts : undefined,
				memory_limit: advMemoryLimit.trim() || undefined,
				description: advDescription.trim() || undefined,
			}),
		{
			onSuccess: () => {
				dbQuery.refetch();
			},
		},
	);
	const rebuildMut = useMutation(
		(_v: void) => api.rebuild(serviceId),
		{ onSuccess: () => dbQuery.refetch() },
	);

	let showFlushDialog = $state(false);
	let flushConfirmInput = $state("");
	const flushMut = useMutation((_v: void) => api.flush(serviceId), {
		onSuccess: () => {
			showFlushDialog = false;
			dbQuery.refetch();
		},
	});

	function statusColor(status: string): string {
		switch (status) {
			case "running": return "bg-green-500";
			case "done": return "bg-blue-500";
			case "error": return "bg-red-500";
			default: return "bg-gray-400";
		}
	}

	function statusLabel(status: string): string {
		if (!status) return "Idle";
		return status.charAt(0).toUpperCase() + status.slice(1);
	}

	const deployMut = useMutation((_v: void) => api.deploy(serviceId), {
		onSuccess: () => dbQuery.refetch(),
	});
	const startMut = useMutation((_v: void) => api.start(serviceId), {
		onSuccess: () => dbQuery.refetch(),
	});
	const stopMut = useMutation((_v: void) => api.stop(serviceId), {
		onSuccess: () => dbQuery.refetch(),
	});
	const deleteMut = useMutation((_v: void) => api.delete(serviceId), {
		onSuccess: () => push(`/dashboard/project/${projectId}/environment/${envId}`),
	});
	const saveEnvMut = useMutation((_v: void) => api.saveEnvironment(serviceId, envText || null), {
		onSuccess: () => dbQuery.refetch(),
	});
	const saveConnMut = useMutation(
		(_v: void) => api.saveConnection(serviceId, externalPort ? parseInt(externalPort) : null),
		{ onSuccess: () => dbQuery.refetch() },
	);

	function copyToClipboard(text: string) {
		navigator.clipboard.writeText(text);
	}

	// Backup state
	let showCreateBackup = $state(false);
	let showDeleteBackup = $state(false);
	let backupToDelete = $state<Backup | null>(null);
	let backupSchedule = $state("");
	let backupDatabase = $state("");

	const backupsQuery = useQuery(() => backupApi.listByService(serviceId));
	const backups = $derived((backupsQuery.data as Backup[] | null) || []);

	const createBackupMut = useMutation(
		(_v: void) => backupApi.create({
			service_type: dbType,
			service_id: serviceId,
			database: backupDatabase || undefined,
			schedule: backupSchedule || undefined,
		}),
		{
			onSuccess: () => {
				backupsQuery.refetch();
				showCreateBackup = false;
				backupSchedule = "";
				backupDatabase = "";
			},
		},
	);

	const deleteBackupMut = useMutation(
		(id: string) => backupApi.delete(id),
		{
			onSuccess: () => {
				backupsQuery.refetch();
				showDeleteBackup = false;
				backupToDelete = null;
			},
		},
	);

	const connectionString = $derived.by(() => {
		if (!db) return "";
		const host = "localhost";
		const port = db.external_port || DB_LABELS[dbType].defaultPort;
		switch (dbType) {
			case "postgres": return `postgresql://user:password@${host}:${port}/db`;
			case "mysql": return `mysql://user:password@${host}:${port}/db`;
			case "mariadb": return `mariadb://user:password@${host}:${port}/db`;
			case "mongo": return `mongodb://user:password@${host}:${port}`;
			case "redis": return `redis://:password@${host}:${port}`;
			case "libsql": return `http://${host}:${port}`;
			default: return "";
		}
	});
</script>

<div class="flex flex-col gap-6">
	<!-- Header -->
	<div class="flex items-center justify-between">
		<div class="flex items-center gap-3">
			<Button variant="ghost" size="icon" onclick={() => push(`/dashboard/project/${projectId}/environment/${envId}`)}>
				<ArrowLeft class="size-4" />
			</Button>
			<div class="flex items-center gap-3">
				<span class="text-2xl">{DB_LABELS[dbType].icon}</span>
				<div>
					<div class="flex items-center gap-2">
						<h1 class="text-2xl font-bold tracking-tight">{db?.name || DB_LABELS[dbType].name}</h1>
						<Badge variant="secondary">{DB_LABELS[dbType].name}</Badge>
					</div>
					{#if db?.app_name}
						<p class="text-sm text-muted-foreground">{db.app_name}</p>
					{/if}
				</div>
			</div>
		</div>
		<div class="flex items-center gap-2">
			<span class="flex items-center gap-1.5 mr-2">
				<span class="size-2 rounded-full {statusColor(db?.application_status || '')}"></span>
				<span class="text-sm text-muted-foreground">{statusLabel(db?.application_status || '')}</span>
			</span>
			{#if db?.application_status !== "running"}
				<Button size="sm" onclick={() => startMut.mutate()} disabled={startMut.isPending}>
					<Play class="mr-1 size-3" /> Start
				</Button>
			{/if}
			<Button size="sm" onclick={() => deployMut.mutate()} disabled={deployMut.isPending}>
				<Rocket class="mr-1 size-3" /> Deploy
			</Button>
			{#if db?.application_status === "running"}
				<Button size="sm" variant="outline" onclick={() => stopMut.mutate()} disabled={stopMut.isPending}>
					<Square class="mr-1 size-3" /> Stop
				</Button>
			{/if}
			<Button size="sm" variant="destructive" onclick={() => { showDeleteDialog = true; deleteConfirmInput = ""; }}>
				<Trash2 class="mr-1 size-3" />
			</Button>
		</div>
	</div>

	<!-- Tabs -->
	<div class="tabs-wrapper">
		<div class="flex gap-1 border-b mb-6">
			{#each ["general", "environment", "connection", "logs", "advanced", "backups"] as tab}
				<button
					class="px-4 py-2 text-sm font-medium transition-colors border-b-2 -mb-px {activeTab === tab ? 'border-primary text-foreground' : 'border-transparent text-muted-foreground hover:text-foreground'}"
					onclick={() => (activeTab = tab)}
				>
					{tab.charAt(0).toUpperCase() + tab.slice(1)}
				</button>
			{/each}
		</div>

		{#if activeTab === "general"}
			<div class="grid gap-6">
				<Card>
					<CardHeader>
						<CardTitle class="text-base">Service Info</CardTitle>
					</CardHeader>
					<CardContent>
						<div class="grid grid-cols-2 gap-4 text-sm">
							<div>
								<span class="text-muted-foreground">Name</span>
								<p class="font-medium">{db?.name || "-"}</p>
							</div>
							<div>
								<span class="text-muted-foreground">App Name</span>
								<p class="font-medium font-mono">{db?.app_name || "-"}</p>
							</div>
							<div>
								<span class="text-muted-foreground">Docker Image</span>
								<p class="font-medium font-mono text-xs">{db?.docker_image || "-"}</p>
							</div>
							<div>
								<span class="text-muted-foreground">Status</span>
								<p class="font-medium">{statusLabel(db?.application_status || '')}</p>
							</div>
							{#if db?.description}
								<div class="col-span-2">
									<span class="text-muted-foreground">Description</span>
									<p class="font-medium">{db.description}</p>
								</div>
							{/if}
							<div>
								<span class="text-muted-foreground">Created</span>
								<p class="font-medium">{db?.created_at ? new Date(db.created_at).toLocaleDateString() : "-"}</p>
							</div>
						</div>
					</CardContent>
				</Card>

				{#if db?.application_status === "running" && connectionString}
					<Card>
						<CardHeader>
							<CardTitle class="text-base">Connection String</CardTitle>
							<CardDescription>Use this to connect your application</CardDescription>
						</CardHeader>
						<CardContent>
							<div class="flex items-center gap-2">
								<code class="flex-1 rounded bg-muted px-3 py-2 text-sm font-mono overflow-x-auto">
									{connectionString}
								</code>
								<Button size="sm" variant="outline" onclick={() => copyToClipboard(connectionString)}>
									<Copy class="size-3" />
								</Button>
							</div>
						</CardContent>
					</Card>
				{/if}
			</div>
		{:else if activeTab === "environment"}
			<Card>
				<CardHeader>
					<CardTitle class="text-base">Environment Variables</CardTitle>
					<CardDescription>Additional environment variables (KEY=value per line)</CardDescription>
				</CardHeader>
				<CardContent>
					<div class="flex flex-col gap-4">
						<Textarea
							placeholder="KEY=value"
							rows={8}
							class="font-mono text-sm"
							bind:value={envText}
						/>
						<div class="flex justify-end">
							<Button onclick={() => saveEnvMut.mutate()} disabled={saveEnvMut.isPending}>
								<Save class="mr-2 size-4" />
								{saveEnvMut.isPending ? "Saving..." : "Save"}
							</Button>
						</div>
					</div>
				</CardContent>
			</Card>
		{:else if activeTab === "connection"}
			<Card>
				<CardHeader>
					<CardTitle class="text-base">External Connection</CardTitle>
					<CardDescription>Map an external port for access outside Docker</CardDescription>
				</CardHeader>
				<CardContent>
					<div class="flex flex-col gap-4">
						<div class="flex items-end gap-4">
							<div class="flex-1 max-w-xs">
								<Label>External Port</Label>
								<Input
									type="number"
									placeholder={DB_LABELS[dbType].defaultPort.toString()}
									bind:value={externalPort}
								/>
							</div>
							<Button onclick={() => saveConnMut.mutate()} disabled={saveConnMut.isPending}>
								<Save class="mr-2 size-4" />
								{saveConnMut.isPending ? "Saving..." : "Save"}
							</Button>
						</div>
					</div>
				</CardContent>
			</Card>
		{:else if activeTab === "logs"}
			<Card>
				<CardHeader>
					<CardTitle class="text-base">Logs</CardTitle>
					<CardDescription>Container logs with line count, since-filter and search (databases-backups task 8).</CardDescription>
				</CardHeader>
				<CardContent class="flex flex-col gap-4">
					<div class="grid grid-cols-1 md:grid-cols-4 gap-3 items-end">
						<div class="grid gap-2">
							<Label for="db-log-tail">Lines</Label>
							<Input id="db-log-tail" type="number" bind:value={logTail} />
						</div>
						<div class="grid gap-2">
							<Label for="db-log-since">Since (date/time)</Label>
							<Input id="db-log-since" type="datetime-local" bind:value={logSince} />
						</div>
						<div class="grid gap-2">
							<Label for="db-log-search">Search</Label>
							<Input id="db-log-search" placeholder="error" bind:value={logSearch} />
						</div>
						<Button variant="outline" onclick={fetchLogs} disabled={logsLoading}>
							<RefreshCw class="size-4" />
							{logsLoading ? "Loading..." : "Fetch"}
						</Button>
					</div>
					{#if logsError}
						<p class="text-sm text-destructive">{logsError}</p>
					{/if}
					<div class="rounded-lg border bg-muted/30 p-4 font-mono text-xs whitespace-pre-wrap max-h-[400px] overflow-y-auto">
						{#if logLines.length === 0}
							<span class="text-muted-foreground">No log lines loaded. Press Fetch.</span>
						{:else}
							{#each logLines as line, i (i)}
								<div class="whitespace-pre-wrap">{line}</div>
							{/each}
						{/if}
					</div>
				</CardContent>
			</Card>
		{:else if activeTab === "advanced"}
			<Card>
				<CardHeader>
					<CardTitle class="text-base">Advanced</CardTitle>
					<CardDescription>Image, command, args and resource settings (databases-backups task 7).</CardDescription>
				</CardHeader>
				<CardContent class="flex flex-col gap-4">
					<div class="grid gap-2">
						<Label for="db-adv-image">Docker Image</Label>
						<Input id="db-adv-image" placeholder="postgres:16" bind:value={advImage} />
					</div>
					<div class="grid gap-2">
						<Label for="db-adv-command">Command <span class="text-muted-foreground text-xs">(replaces the image's default command)</span></Label>
						<Input id="db-adv-command" placeholder="postgres" bind:value={advCommand} />
					</div>
					<div class="grid gap-2">
						<Label for="db-adv-args">Args <span class="text-muted-foreground text-xs">(space-separated, after the command)</span></Label>
						<Input id="db-adv-args" placeholder="-c shared_buffers=256MB" bind:value={advArgs} />
					</div>
					{#if HAS_CONFIG}
						<div class="grid gap-2">
							<Label for="db-adv-config">Custom config</Label>
							<Textarea
								id="db-adv-config"
								placeholder={dbType === "postgres" ? "max_connections = 200" : ""}
								rows={8}
								class="font-mono text-sm"
								bind:value={advConfig}
							/>
							<p class="text-xs text-muted-foreground">
								The engine reads this file at every start. Blank uses its own defaults. Redeploy to apply.
							</p>
						</div>
					{/if}
					{#if HAS_INIT_SCRIPTS}
						<div class="grid gap-2">
							<Label>Init scripts</Label>
							<p class="text-xs text-muted-foreground">
								Init scripts run on the first start only, while the data directory is empty. A database that
								has started once never runs them again, so a script added here runs only when a new
								database is first deployed.
							</p>
							{#each advInitScripts as script, i (i)}
								<div class="grid gap-2 rounded-lg border p-3">
									<Input placeholder="01-init.sql" bind:value={script.filename} />
									<Textarea placeholder="CREATE TABLE ..." rows={5} class="font-mono text-sm" bind:value={script.content} />
									<div>
										<Button variant="ghost" size="sm" onclick={() => advInitScripts.splice(i, 1)}>
											<Trash2 class="mr-1 size-3" /> Remove
										</Button>
									</div>
								</div>
							{/each}
							<Button variant="outline" size="sm" onclick={() => advInitScripts.push({ filename: "", content: "" })}>
								<Plus class="mr-1 size-3" /> Add script
							</Button>
						</div>
					{/if}
					{#if CAN_FLUSH}
						<div class="grid gap-2">
							<Label>Flush</Label>
							<p class="text-xs text-muted-foreground">Removes every key of the database. This cannot be undone.</p>
							<div>
								<Button
									variant="destructive"
									size="sm"
									onclick={() => {
										showFlushDialog = true;
										flushConfirmInput = "";
									}}
								>
									Flush database
								</Button>
							</div>
						</div>
					{/if}
					<div class="grid gap-2">
						<Label for="db-adv-memory">Memory Limit <span class="text-muted-foreground text-xs">(Docker format, e.g. 512m)</span></Label>
						<Input id="db-adv-memory" placeholder="512m" bind:value={advMemoryLimit} />
					</div>
					<div class="grid gap-2">
						<Label for="db-adv-description">Description</Label>
						<Input id="db-adv-description" bind:value={advDescription} />
					</div>
					{#if updateMut.isError}
						<p class="text-sm text-destructive">{updateMut.error}</p>
					{/if}
					<div class="flex items-center gap-3">
						<Button onclick={() => updateMut.mutate()} disabled={updateMut.isPending}>
							<Save class="size-4" />
							{updateMut.isPending ? "Saving..." : "Save Changes"}
						</Button>
						<Button variant="outline" onclick={() => rebuildMut.mutate()} disabled={rebuildMut.isPending}>
							<Rocket class="size-4" />
							{rebuildMut.isPending ? "Rebuilding..." : "Rebuild"}
						</Button>
					</div>
				</CardContent>
			</Card>
		{:else if activeTab === "backups"}
			<Card>
				<CardHeader class="flex flex-row items-center justify-between">
					<div>
						<CardTitle class="text-base">Backups</CardTitle>
						<CardDescription>Database backup schedules with automatic retention</CardDescription>
					</div>
					<Button size="sm" onclick={() => { showCreateBackup = true; backupSchedule = ""; backupDatabase = ""; }}>
						<Plus class="mr-1 size-3" /> Create Backup
					</Button>
				</CardHeader>
				<CardContent>
					{#if backupsQuery.isLoading}
						<div class="space-y-3">
							{#each Array(3) as _}
								<div class="h-14 bg-muted/30 rounded animate-pulse"></div>
							{/each}
						</div>
					{:else if backups.length === 0}
						<div class="flex flex-col items-center justify-center py-12 text-center">
							<Database class="size-8 text-muted-foreground/40 mb-3" />
							<p class="text-sm text-muted-foreground">No backups configured.</p>
							<p class="text-xs text-muted-foreground mt-1">Create a backup to protect your database data.</p>
						</div>
					{:else}
						<div class="rounded-lg border">
							<table class="w-full text-sm">
								<thead>
									<tr class="border-b bg-muted/30">
										<th class="text-left font-medium px-4 py-2.5 text-muted-foreground">Schedule</th>
										<th class="text-left font-medium px-4 py-2.5 text-muted-foreground">Status</th>
										<th class="text-left font-medium px-4 py-2.5 text-muted-foreground">Database</th>
										<th class="text-left font-medium px-4 py-2.5 text-muted-foreground hidden sm:table-cell">Created</th>
										<th class="text-right font-medium px-4 py-2.5 text-muted-foreground">Actions</th>
									</tr>
								</thead>
								<tbody class="divide-y">
									{#each backups as backup (backup.id)}
										<tr class="hover:bg-muted/40 transition-colors">
											<td class="px-4 py-3 font-mono text-xs">{backup.schedule || "Manual"}</td>
											<td class="px-4 py-3">
												<span class="inline-flex items-center gap-1.5">
													<span class="size-2 rounded-full {backup.enabled ? 'bg-emerald-500' : 'bg-muted-foreground/40'}"></span>
													{backup.enabled ? "Active" : "Inactive"}
												</span>
											</td>
											<td class="px-4 py-3 text-xs">{backup.service_type}</td>
											<td class="px-4 py-3 text-xs text-muted-foreground hidden sm:table-cell">
												{new Date(backup.created_at).toLocaleDateString()}
											</td>
											<td class="px-4 py-3 text-right">
												<Button variant="ghost" size="sm" onclick={() => { backupToDelete = backup; showDeleteBackup = true; }}>
													<Trash2 class="size-4 text-destructive" />
												</Button>
											</td>
										</tr>
									{/each}
								</tbody>
							</table>
						</div>
					{/if}
				</CardContent>
			</Card>
		{/if}
	</div>
</div>

<!-- Create Backup Dialog -->
<Dialog open={showCreateBackup} onOpenChange={(v) => { if (!v) showCreateBackup = false; }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Create Backup</DialogTitle>
			<DialogDescription>Configure a backup schedule for this database.</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-4 py-4">
			<div>
				<Label>Schedule (cron)</Label>
				<Input placeholder="0 2 * * *" bind:value={backupSchedule} />
				<p class="text-xs text-muted-foreground mt-1">Leave empty for manual-only backups.</p>
			</div>
			<div>
				<Label>Database Name</Label>
				<Input placeholder="mydb" bind:value={backupDatabase} />
			</div>
		</div>
		<DialogFooter>
			<Button variant="outline" onclick={() => (showCreateBackup = false)}>Cancel</Button>
			<Button onclick={() => createBackupMut.mutate()} disabled={createBackupMut.isPending}>
				{createBackupMut.isPending ? "Creating..." : "Create"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Delete Backup Dialog -->
<Dialog open={showDeleteBackup} onOpenChange={(v) => { if (!v) { showDeleteBackup = false; backupToDelete = null; } }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Delete Backup</DialogTitle>
			<DialogDescription>Are you sure you want to delete this backup schedule? This action cannot be undone.</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<Button variant="outline" onclick={() => { showDeleteBackup = false; backupToDelete = null; }}>Cancel</Button>
			<Button variant="destructive" onclick={() => backupToDelete && deleteBackupMut.mutate(backupToDelete.id)} disabled={deleteBackupMut.isPending}>
				{deleteBackupMut.isPending ? "Deleting..." : "Delete"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Flush Dialog -->
<Dialog bind:open={showFlushDialog}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Flush {DB_LABELS[dbType].name}</DialogTitle>
			<DialogDescription>
				This removes every key in <strong>{db?.name}</strong>. It cannot be undone. Type
				<strong>flush</strong> to confirm.
			</DialogDescription>
		</DialogHeader>
		<div class="py-4">
			<Input placeholder='Type "flush" to confirm' bind:value={flushConfirmInput} />
		</div>
		<DialogFooter>
			<Button variant="outline" onclick={() => (showFlushDialog = false)}>Cancel</Button>
			<Button
				variant="destructive"
				onclick={() => flushMut.mutate()}
				disabled={flushMut.isPending || flushConfirmInput !== "flush"}
			>
				{flushMut.isPending ? "Flushing..." : "Flush"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Delete Dialog -->
<Dialog bind:open={showDeleteDialog}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Delete {DB_LABELS[dbType].name}</DialogTitle>
			<DialogDescription>
				Type <strong>{db?.name}</strong> to confirm deletion. This action cannot be undone.
			</DialogDescription>
		</DialogHeader>
		<div class="py-4">
			<Input
				placeholder={`Type "${db?.name}" to confirm`}
				bind:value={deleteConfirmInput}
			/>
		</div>
		<DialogFooter>
			<Button variant="outline" onclick={() => (showDeleteDialog = false)}>Cancel</Button>
			<Button
				variant="destructive"
				onclick={() => {
					if (db && deleteConfirmInput === db.name) {
						deleteMut.mutate();
					}
				}}
				disabled={deleteMut.isPending || deleteConfirmInput !== db?.name}
			>
				{deleteMut.isPending ? "Deleting..." : "Delete"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
