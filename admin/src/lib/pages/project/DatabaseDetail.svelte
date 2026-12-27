<script lang="ts">
	import { push } from "svelte-spa-router";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import type { Schema } from "$lib/api/generated";
	import { ArrowLeft, Play, Square, Rocket, Trash2, Save, Copy, RefreshCw, Plus } from "lucide-svelte";
	import { Card, CardHeader, CardTitle, CardDescription, CardContent } from "$lib/components/ui/card";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Badge } from "$lib/components/ui/badge";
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
		databaseApi,
		enginesApi,
		type EngineDescription,
		type DatabaseConnection,
		type DatabaseInitScript,
	} from "$lib/api/client";
	import SettingsForm from "$lib/components/shared/SettingsForm.svelte";
	import type { Field } from "$lib/components/shared/ResourceForm.svelte";
	import DatabaseAdmin from "./database/DatabaseAdmin.svelte";
	import DatabaseBrowser from "./database/DatabaseBrowser.svelte";
	import DatabaseBackups from "./database/DatabaseBackups.svelte";
	import DatabaseImport from "./database/DatabaseImport.svelte";
	import DeploymentLogs from "$lib/components/DeploymentLogs.svelte";

	// One page for every engine (P17.S05). What an engine can do comes from
	// `GET /database-engines`, so a database of an engine added since needs no page code.
	let { params }: { params: { projectId: string; envId: string; engine: string; serviceId: string } } = $props();

	type Database = Schema<"DatabaseResponse">;

	const enginesQuery = useQuery(() => enginesApi.list());
	const engine = $derived((enginesQuery.data ?? []).find((e) => e.slug === params.engine) ?? null);

	let db = $state<Database | null>(null);
	let dbError = $state<string | null>(null);
	let dbLoading = $state(true);

	async function load() {
		dbError = null;
		try {
			db = await databaseApi(params.engine).detail(params.serviceId);
		} catch (e) {
			dbError = e instanceof Error ? e.message : String(e);
		} finally {
			dbLoading = false;
		}
	}

	$effect(() => {
		void params.engine;
		void params.serviceId;
		void load();
	});

	function copyToClipboard(text: string) {
		navigator.clipboard.writeText(text);
	}

	function statusLabel(status: string): string {
		if (!status) return "Idle";
		return status.charAt(0).toUpperCase() + status.slice(1);
	}

	function statusColor(status: string): string {
		switch (status) {
			case "running": return "bg-green-500";
			case "done": return "bg-blue-500";
			case "error": return "bg-red-500";
			default: return "bg-gray-400";
		}
	}

	// ── Tabs ────────────────────────────────────────────────────────────
	type Tab = "general" | "environment" | "connection" | "logs" | "advanced" | "import" | "databases" | "backups" | "browser";

	const TABS: { id: Tab; label: string; shown: (engine: EngineDescription) => boolean }[] = [
		{ id: "general", label: "General", shown: () => true },
		{ id: "environment", label: "Environment", shown: () => true },
		{ id: "connection", label: "Connection", shown: (e) => e.internal_port != null },
		{ id: "logs", label: "Logs", shown: () => true },
		{ id: "advanced", label: "Advanced", shown: () => true },
		{ id: "import", label: "Import", shown: (e) => e.import },
		{ id: "databases", label: "Databases", shown: (e) => e.admin },
		{ id: "backups", label: "Backups", shown: (e) => e.backup },
		{ id: "browser", label: "Browse", shown: (e) => ["postgres", "postgis", "timescaledb", "mysql", "mariadb", "mongo", "redis", "keydb", "dragonfly", "valkey"].includes(e.slug) },
	];

	const tabs = $derived(engine ? TABS.filter((tab) => tab.shown(engine)) : TABS.filter((tab) => ["general", "environment", "logs", "advanced"].includes(tab.id)));
	let activeTab = $state<Tab>("general");

	$effect(() => {
		if (engine && !tabs.some((tab) => tab.id === activeTab)) activeTab = "general";
	});

	// ── Lifecycle ───────────────────────────────────────────────────────
	const deployMut = useMutation((_v: void) => databaseApi(params.engine).deploy(params.serviceId), {
		onSuccess: () => void load(),
	});
	const startMut = useMutation((_v: void) => databaseApi(params.engine).start(params.serviceId), {
		onSuccess: () => void load(),
	});
	const stopMut = useMutation((_v: void) => databaseApi(params.engine).stop(params.serviceId), {
		onSuccess: () => void load(),
	});
	const deleteMut = useMutation((_v: void) => databaseApi(params.engine).delete(params.serviceId), {
		onSuccess: () => push(`/dashboard/project/${params.projectId}/environment/${params.envId}`),
	});

	let showDeleteDialog = $state(false);
	let deleteConfirmInput = $state("");

	// ── Environment ─────────────────────────────────────────────────────
	let envText = $state("");
	const saveEnvMut = useMutation(
		(_v: void) => databaseApi(params.engine).saveEnvironment(params.serviceId, envText || null),
		{ onSuccess: () => void load() },
	);

	// ── Connection ──────────────────────────────────────────────────────
	let externalPort = $state("");
	const saveConnMut = useMutation(
		(_v: void) =>
			databaseApi(params.engine).saveConnection(params.serviceId, externalPort ? parseInt(externalPort) : null),
		{ onSuccess: () => void load() },
	);
	const connectionQuery = useQuery(() => databaseApi(params.engine).connection(params.serviceId));
	const connection = $derived<DatabaseConnection | null>(connectionQuery.data ?? null);

	// ── Logs ────────────────────────────────────────────────────────────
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
			const result = await databaseApi(params.engine).logs(params.serviceId, {
				tail: Number(logTail) || 200,
				since,
				search: logSearch.trim() || undefined,
			});
			logLines = (result.logs ?? "").split("\n").filter((l: string) => l.length > 0);
		} catch (e) {
			logsError = e instanceof Error ? e.message : String(e);
		} finally {
			logsLoading = false;
		}
	}

	// ── Advanced: the settings of the row ───────────────────────────────
	type Settings = {
		docker_image: string;
		description: string;
		command: string;
		args: string[];
		config: string;
		memory_limit: string;
		memory_reservation: string;
		cpu_limit: string;
		cpu_reservation: string;
		enable_ssl: boolean;
		ssl_mode: string;
	};

	function readSettings(row: Database): Settings {
		return {
			docker_image: row.docker_image,
			description: row.description ?? "",
			command: row.command ?? "",
			args: Array.isArray(row.args) ? row.args.filter((arg): arg is string => typeof arg === "string") : [],
			config: row.config ?? "",
			memory_limit: row.memory_limit ?? "",
			memory_reservation: row.memory_reservation ?? "",
			cpu_limit: row.cpu_limit ?? "",
			cpu_reservation: row.cpu_reservation ?? "",
			enable_ssl: row.enable_ssl,
			ssl_mode: row.ssl_mode || "verify-full",
		};
	}

	function writeSettings(values: Settings): Promise<Database> {
		// A blank limit, command or image is left as it is: the API reads an absent field as no change.
		const filled = (text: string) => text.trim() || undefined;
		return databaseApi(params.engine).save(params.serviceId, {
			docker_image: filled(values.docker_image),
			description: values.description,
			command: filled(values.command),
			args: engine?.has_args ? values.args : undefined,
			config: engine?.config_path ? values.config : undefined,
			memory_limit: filled(values.memory_limit),
			memory_reservation: filled(values.memory_reservation),
			cpu_limit: filled(values.cpu_limit),
			cpu_reservation: filled(values.cpu_reservation),
			enable_ssl: engine?.tls ? values.enable_ssl : undefined,
			ssl_mode: engine?.tls ? values.ssl_mode : undefined,
		});
	}

	const settingsFields = $derived.by(() => {
		const list: Field<Settings>[] = [
			{ kind: "text", name: "docker_image", label: "Docker image", placeholder: engine?.default_image },
			{ kind: "text", name: "command", label: "Command", help: "Replaces the image's default command." },
		];
		if (engine?.has_args) {
			list.push({
				kind: "list",
				name: "args",
				label: "Args",
				placeholder: "-c shared_buffers=256MB",
				help: "One per line, after the command and after what makes the server read its config file.",
			});
		}
		if (engine?.config_path) {
			list.push({
				kind: "code",
				name: "config",
				label: "Custom config",
				help: `Read from ${engine.config_path} at every start. Blank uses the engine's own. Redeploy to apply.`,
			});
		}
		list.push(
			{ kind: "text", name: "description", label: "Description" },
			{ kind: "text", name: "memory_limit", label: "Memory limit", placeholder: "512m" },
			{ kind: "text", name: "memory_reservation", label: "Memory reservation", placeholder: "256m" },
			{ kind: "text", name: "cpu_limit", label: "CPU limit", placeholder: "0.50" },
			{ kind: "text", name: "cpu_reservation", label: "CPU reservation", placeholder: "0.25" },
		);
		if (engine?.tls) {
			list.push(
				{
					kind: "toggle",
					name: "enable_ssl",
					label: "Speak TLS",
					help: "With a certificate the CA of the server issues. Takes effect on the next deploy.",
				},
				{
					kind: "select",
					name: "ssl_mode",
					label: "What a client is told to ask of the connection",
					options: [
						{ value: "require", label: "require" },
						{ value: "verify-ca", label: "verify-ca" },
						{ value: "verify-full", label: "verify-full" },
					],
				},
			);
		}
		return list;
	});

	// ── Advanced: init scripts, flush, rebuild ──────────────────────────
	let initScripts = $state<DatabaseInitScript[]>([]);
	let readFrom = "";
	$effect(() => {
		if (db && readFrom !== db.id) {
			readFrom = db.id;
			initScripts = ((db.init_scripts ?? []) as DatabaseInitScript[]).map((script) => ({ ...script }));
		}
	});

	const saveScriptsMut = useMutation(
		(_v: void) => databaseApi(params.engine).save(params.serviceId, { init_scripts: initScripts }),
		{ onSuccess: (stored) => (db = stored) },
	);

	const rebuildMut = useMutation((_v: void) => databaseApi(params.engine).rebuild(params.serviceId), {
		onSuccess: () => void load(),
	});

	let showFlushDialog = $state(false);
	let flushConfirmInput = $state("");
	const flushMut = useMutation((_v: void) => databaseApi(params.engine).flush(params.serviceId), {
		onSuccess: () => {
			showFlushDialog = false;
			void load();
		},
	});

	// ── Import ──────────────────────────────────────────────────────────
	let importTarget = $state("");
	let logicalTargets = $state<string[]>([]);
	let targetsLoaded = false;
	$effect(() => {
		if (activeTab === "import" && engine?.admin && !targetsLoaded) {
			targetsLoaded = true;
			databaseApi(params.engine)
				.logicalDatabases(params.serviceId)
				.then(
					(rows) => (logicalTargets = rows.map((row) => row.name)),
					() => (logicalTargets = []),
				);
		}
	});

	function back() {
		push(`/dashboard/project/${params.projectId}/environment/${params.envId}`);
	}
</script>

{#if enginesQuery.data && !engine}
	<div class="flex flex-col items-center gap-3 py-12 text-center">
		<p class="text-sm text-destructive">Unknown database engine: {params.engine}</p>
		<Button variant="outline" onclick={back}>Back to the environment</Button>
	</div>
{:else}
<div class="flex flex-col gap-6">
	<div class="flex items-center justify-between">
		<div class="flex items-center gap-3">
			<Button variant="ghost" size="icon" onclick={back}>
				<ArrowLeft class="size-4" />
			</Button>
			<div>
				<div class="flex items-center gap-2">
					<h1 class="text-2xl font-bold tracking-tight">{db?.name || engine?.label || params.engine}</h1>
					{#if engine}<Badge variant="secondary">{engine.label}</Badge>{/if}
				</div>
				{#if db?.app_name}
					<p class="text-sm text-muted-foreground">{db.app_name}</p>
				{/if}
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

	{#if dbError}
		<p role="alert" class="text-sm text-destructive">{dbError}</p>
	{:else if dbLoading}
		<p role="status" class="text-sm text-muted-foreground">Loading…</p>
	{/if}

	<div class="tabs-wrapper">
		<div class="flex gap-1 border-b mb-6">
			{#each tabs as tab (tab.id)}
				<button
					class="px-4 py-2 text-sm font-medium transition-colors border-b-2 -mb-px {activeTab === tab.id ? 'border-primary text-foreground' : 'border-transparent text-muted-foreground hover:text-foreground'}"
					onclick={() => (activeTab = tab.id)}
				>
					{tab.label}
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

				{#if connection}
					<Card>
						<CardHeader>
							<CardTitle class="text-base">Connection String</CardTitle>
							<CardDescription>
								{connection.masked ? "The password is a mask: your role does not read secrets. " : ""}
								{connection.enable_ssl ? `TLS: ${connection.ssl_mode}.` : "TLS is off."}
							</CardDescription>
						</CardHeader>
						<CardContent class="flex flex-col gap-3">
							{#each [connection.internal_url, connection.external_url] as url}
								{#if url}
									<div class="flex items-center gap-2">
										<code class="flex-1 rounded bg-muted px-3 py-2 text-sm font-mono overflow-x-auto">{url}</code>
										<Button size="sm" variant="outline" onclick={() => copyToClipboard(url)}>
											<Copy class="size-3" />
										</Button>
									</div>
								{/if}
							{/each}
							{#if connection.ca}
								<p class="text-xs text-muted-foreground">
									<a class="underline" href={`/api/v1${connection.ca.url}`} download={connection.ca.file}>Download the CA certificate</a>
									{#if connection.certificate}
										; the server certificate is valid until {new Date(connection.certificate.valid_until).toLocaleString()}.
									{/if}
								</p>
							{/if}
						</CardContent>
					</Card>
				{/if}

				{#if db?.last_deployment_id}
					<Card>
						<CardHeader>
							<CardTitle class="text-base">Latest deploy log</CardTitle>
						</CardHeader>
						<CardContent>
							{#key db.last_deployment_id}
								<DeploymentLogs deploymentId={db.last_deployment_id} />
							{/key}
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
						<Textarea placeholder="KEY=value" rows={8} class="font-mono text-sm" bind:value={envText} />
						{#if saveEnvMut.isError}
							<p role="alert" class="text-sm text-destructive">{saveEnvMut.error}</p>
						{/if}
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
					<div class="flex items-end gap-4">
						<div class="flex-1 max-w-xs">
							<Label for="db-external-port">External Port</Label>
							<Input id="db-external-port" type="number" placeholder={String(engine?.internal_port ?? "")} bind:value={externalPort} />
						</div>
						<Button onclick={() => saveConnMut.mutate()} disabled={saveConnMut.isPending}>
							<Save class="mr-2 size-4" />
							{saveConnMut.isPending ? "Saving..." : "Save"}
						</Button>
					</div>
					{#if saveConnMut.isError}
						<p role="alert" class="text-sm text-destructive mt-2">{saveConnMut.error}</p>
					{/if}
				</CardContent>
			</Card>
		{:else if activeTab === "logs"}
			<Card>
				<CardHeader>
					<CardTitle class="text-base">Logs</CardTitle>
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
			{#if db}
				<div class="flex flex-col gap-6">
					<SettingsForm
						fields={settingsFields}
						resource={db}
						read={readSettings}
						write={writeSettings}
						title="Settings"
						description="The image, the resources of the container, its config file and TLS."
					/>
				</div>
			{/if}
			{#if engine?.init_script_extensions}
				<Card>
					<CardHeader>
						<CardTitle class="text-base">Init scripts</CardTitle>
						<CardDescription>
							The image runs them on the first start alone, while the data directory is empty, so a script
							added here runs only when a new database is first deployed. Files ending in
							{engine.init_script_extensions.map((extension) => `.${extension}`).join(", ")}.
						</CardDescription>
					</CardHeader>
					<CardContent class="flex flex-col gap-4">
						{#each initScripts as script, i (i)}
							<div class="grid gap-2 rounded-lg border p-3">
								<Input placeholder="01-init.sql" bind:value={script.filename} />
								<Textarea placeholder="CREATE TABLE ..." rows={5} class="font-mono text-sm" bind:value={script.content} />
								<div>
									<Button variant="ghost" size="sm" onclick={() => initScripts.splice(i, 1)}>
										<Trash2 class="mr-1 size-3" /> Remove
									</Button>
								</div>
							</div>
						{/each}
						<Button variant="outline" size="sm" onclick={() => initScripts.push({ filename: "", content: "" })}>
							<Plus class="mr-1 size-3" /> Add script
						</Button>
						{#if saveScriptsMut.isError}
							<p role="alert" class="text-sm text-destructive">{saveScriptsMut.error}</p>
						{/if}
						<Button
							variant="outline"
							onclick={() => saveScriptsMut.mutate()}
							disabled={saveScriptsMut.isPending || initScripts.some((script) => !script.filename || !script.content)}
						>
							<Save class="mr-2 size-4" /> Save scripts
						</Button>
					</CardContent>
				</Card>
			{/if}
			<div class="flex items-center gap-3">
				<Button variant="outline" onclick={() => rebuildMut.mutate()} disabled={rebuildMut.isPending}>
					<Rocket class="size-4" />
					{rebuildMut.isPending ? "Rebuilding..." : "Rebuild"}
				</Button>
				{#if engine?.flush}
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
				{/if}
			</div>
		{:else if activeTab === "import"}
			<DatabaseImport engine={params.engine} serviceId={params.serviceId} targets={logicalTargets} preset={importTarget} />
		{:else if activeTab === "databases"}
			<DatabaseAdmin
				engine={params.engine}
				serviceId={params.serviceId}
				onimport={(database) => {
					importTarget = database;
					activeTab = "import";
				}}
				queryStats={engine?.query_stats ?? false}
			/>
		{:else if activeTab === "browser"}
			<DatabaseBrowser engine={params.engine} serviceId={params.serviceId} />
		{:else if activeTab === "backups"}
			{#if db}
				<DatabaseBackups engine={params.engine} serviceId={params.serviceId} appName={db.app_name} walArchiving={engine?.wal_archiving ?? false} />
			{/if}
		{/if}
	</div>
</div>

<!-- Flush Dialog -->
<Dialog bind:open={showFlushDialog}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Flush {engine?.label ?? params.engine}</DialogTitle>
			<DialogDescription>
				This removes every key in <strong>{db?.name}</strong>. It cannot be undone. Type
				<strong>flush</strong> to confirm.
			</DialogDescription>
		</DialogHeader>
		<div class="py-4">
			<Input placeholder='Type "flush" to confirm' bind:value={flushConfirmInput} />
		</div>
		{#if flushMut.isError}
			<p role="alert" class="text-sm text-destructive">{flushMut.error}</p>
		{/if}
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
			<DialogTitle>Delete {db?.name || engine?.label}</DialogTitle>
			<DialogDescription>
				Type <strong>{db?.name}</strong> to confirm deletion. This action cannot be undone.
			</DialogDescription>
		</DialogHeader>
		<div class="py-4">
			<Input placeholder={`Type "${db?.name}" to confirm`} bind:value={deleteConfirmInput} />
		</div>
		<DialogFooter>
			<Button variant="outline" onclick={() => (showDeleteDialog = false)}>Cancel</Button>
			<Button
				variant="destructive"
				onclick={() => {
					if (db && deleteConfirmInput === db.name) deleteMut.mutate();
				}}
				disabled={deleteMut.isPending || deleteConfirmInput !== db?.name}
			>
				{deleteMut.isPending ? "Deleting..." : "Delete"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
{/if}
