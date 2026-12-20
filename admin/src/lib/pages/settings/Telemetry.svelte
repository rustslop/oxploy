<script lang="ts">
	import { untrack } from "svelte";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Activity, Plus, RadioTower, SatelliteDish, TestTubeDiagonal, Trash2, Waypoints } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import NumberTile from "$lib/components/shared/NumberTile.svelte";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import {
		Dialog,
		DialogClose,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
	} from "$lib/components/ui/dialog";
	import {
		telemetryApi,
		type TelemetryKind,
		type TelemetryProvider,
		type TelemetryChange,
		type TelemetryProviderBody,
		type TelemetryServer,
		type TelemetrySignal,
	} from "$lib/api/client";

	// The backends the servers send what they measure and what their containers write to (OBS-018).
	// A server sends from one collector, started again from the providers chosen for it.
	const types = useQuery(() => telemetryApi.types());
	const providers = useQuery(() => telemetryApi.list());
	// Every server is asked about its collector, so they are read once, and again after a change.
	const servers = useQuery(() => telemetryApi.servers());

	const typeOf = (kind: TelemetryKind) => types.data?.find((type) => type.kind === kind);
	const labelOf = (kind: TelemetryKind) => typeOf(kind)?.label ?? kind;
	const nameOf = (id: string) => providers.data?.find((provider) => provider.id === id)?.name ?? id;

	/** A line under a table: what a change came to, or why it did not go as asked. */
	type Note = { text: string; bad: boolean };

	// ── The tiles ────────────────────────────────────────────────────────

	const shipping = $derived(providers.data?.filter((provider) => provider.enabled).length ?? null);
	const sending = $derived(
		servers.data?.filter((server) => server.telemetry_provider_ids.length > 0).length ?? null,
	);
	const running = $derived(servers.data?.filter((server) => server.status === "running").length ?? null);

	// ── The providers ────────────────────────────────────────────────────

	const SIGNALS: readonly TelemetrySignal[] = ["logs", "metrics"];

	/** The names of the settings of every kind of backend, as `GET /telemetry/providers/types` lists them. */
	type SettingName = keyof TelemetryProvider["settings"];
	const SETTING_NAMES = [
		"endpoint",
		"api_key",
		"username",
		"tenant_id",
		"license_key",
		"region",
		"org",
		"bucket",
		"site",
		"access_key_id",
		"secret_access_key",
		"log_group",
		"log_stream",
		"index",
		"sourcetype",
		"metrics_index",
	] as const satisfies readonly SettingName[];
	const isSettingName = (name: string): name is SettingName => (SETTING_NAMES as readonly string[]).includes(name);

	type ProviderValues = {
		name: string;
		kind: TelemetryKind;
		logs: boolean;
		metrics: boolean;
		enabled: boolean;
	} & Record<SettingName, string>;

	const KEPT_KEY = "A key is saved. Leave this empty to keep it.";
	// The backend a new provider starts as.
	const FIRST_KIND: TelemetryKind = "otlp";

	function blank(): ProviderValues {
		const empty: ProviderValues = {
			name: "",
			kind: FIRST_KIND,
			logs: true,
			metrics: true,
			enabled: true,
			...(Object.fromEntries(SETTING_NAMES.map((name) => [name, ""])) as Record<SettingName, string>),
		};
		return empty;
	}

	/** The form shows what is saved: a key as an empty field, since an answer never sends one back. */
	function read(provider: TelemetryProvider): ProviderValues {
		const values = blank();
		for (const name of SETTING_NAMES) {
			const saved = provider.settings[name];
			if (typeof saved === "string") values[name] = saved;
		}
		return {
			...values,
			name: provider.name,
			kind: provider.kind,
			logs: provider.signals.includes("logs"),
			metrics: provider.signals.includes("metrics"),
			enabled: provider.enabled,
		};
	}

	let showCreate = $state(false);
	let editing = $state<TelemetryProvider | null>(null);
	let values = $state<ProviderValues>(blank());
	// The backend the values were loaded for: where the form was opened on a provider, its saved
	// signals stand.
	let loadedKind: TelemetryKind = FIRST_KIND;
	let changeNote = $state<Note | null>(null);

	function openCreate() {
		save.reset();
		testNote = null;
		loadedKind = FIRST_KIND;
		values = blank();
		changeNote = null;
		showCreate = true;
	}

	function openEdit(provider: TelemetryProvider) {
		save.reset();
		loadedKind = provider.kind;
		values = read(provider);
		changeNote = null;
		showCreate = false;
		editing = provider;
	}

	// The signals follow the backend picked: when it changes, each one it takes is chosen.
	$effect(() => {
		const kind = values.kind;
		if (kind === loadedKind) return;
		loadedKind = kind;
		untrack(() => {
			const taken = typeOf(kind)?.signals ?? [];
			for (const signal of SIGNALS) values[signal] = taken.includes(signal);
		});
	});

	/** The keys that are saved on the provider edited, so that their fields need nothing typed. */
	const savedKeys = $derived.by(() => {
		const saved = editing?.settings ?? {};
		return new Set(SETTING_NAMES.filter((name) => saved[name] === true));
	});

	const fields = $derived.by(() => {
		const list: Field<ProviderValues>[] = [
			{ kind: "text", name: "name", label: "Name", required: true },
			{
				kind: "select",
				name: "kind",
				label: "Backend",
				options: (types.data ?? []).map((type) => ({ value: type.kind, label: type.label })),
			},
		];
		const taken = typeOf(values.kind)?.signals ?? [];
		// The same key of another backend is not the one saved: the provider is being changed into it.
		const saved = values.kind === editing?.kind;
		if (taken.includes("logs") && taken.includes("metrics")) {
			list.push({ kind: "toggle", name: "logs", label: "Send logs" });
			list.push({ kind: "toggle", name: "metrics", label: "Send metrics" });
		}
		list.push({
			kind: "toggle",
			name: "enabled",
			label: "Ships: the collectors of the servers that chose it are started again from it",
		});
		for (const field of typeOf(values.kind)?.fields ?? []) {
			const kept = saved && field.key && savedKeys.has(field.name as SettingName);
			const typed: Field<ProviderValues> = {
				kind: "text",
				name: field.name as SettingName,
				label: field.label,
				required:
					!kept &&
					(field.needed === "always" ||
						(field.needed === "logs" && values.logs) ||
						(field.needed === "metrics" && values.metrics)),
				help: kept ? KEPT_KEY : undefined,
			};
			list.push(field.key ? { ...typed, kind: "secret" } : typed);
		}
		return list;
	});

	function signalsOf(typed: ProviderValues): TelemetrySignal[] {
		return SIGNALS.filter((signal) => typed[signal]);
	}

	/** The settings as the request spells them: a field left empty is left out, and a key left out keeps the one saved. */
	function settingsOf(typed: ProviderValues): Record<string, string> {
		const settings: Record<string, string> = {};
		for (const field of typeOf(typed.kind)?.fields ?? []) {
			const text = typed[field.name as SettingName]?.trim() ?? "";
			if (text !== "") settings[field.name] = text;
		}
		return settings;
	}

	function bodyOf(typed: ProviderValues): TelemetryProviderBody {
		return {
			name: typed.name.trim(),
			kind: typed.kind,
			signals: signalsOf(typed),
			enabled: typed.enabled,
			settings: settingsOf(typed),
		};
	}

	// A provider made sends to no server yet, so its answer is read as a change that applied to none.
	const save = useMutation(
		(typed: ProviderValues): Promise<TelemetryChange> =>
			editing
				? telemetryApi.update(editing.id, bodyOf(typed))
				: telemetryApi.create(bodyOf(typed)).then((provider) => ({ ...provider, warning: null, reapplied: false })),
		{
			onSuccess: (stored) => {
				const said = [
					stored.reapplied ? "The collectors of the servers that send to it were started again." : "",
					stored.warning ?? "",
				].filter(Boolean).join(" ");
				changeNote = said ? { text: said, bad: stored.warning !== null } : null;
				// The form stays on what is saved, so that a second change needs no reopening.
				showCreate = false;
				editing = stored;
				loadedKind = stored.kind;
				values = read(stored);
				void providers.refetch();
				void servers.refetch();
			},
		},
	);

	// A test sends a real point, or a real log line, to the backend, from the settings as typed.
	let testNote = $state<string | null>(null);
	const test = useMutation(
		(_v: void) => telemetryApi.test({ kind: values.kind, signals: signalsOf(values), settings: settingsOf(values) }),
		{ onSuccess: (stored) => (testNote = stored.message) },
	);

	let tested = $state<TelemetryProvider | null>(null);
	let savedTestNote = $state<string | null>(null);
	let savedTestError = $state<string | null>(null);
	const testSaved = useMutation((provider: TelemetryProvider) => telemetryApi.testSaved(provider.id), {
		onSuccess: (stored, provider) => {
			tested = null;
			savedTestNote = `${provider.name}: ${stored.message}`;
		},
		onError: (message) => {
			savedTestError = tested ? `${tested.name}: ${message}` : message;
			tested = null;
		},
	});

	// A test sends what is saved, so it is the one to use where a key is saved and not typed again.
	function testSavedOf(provider: TelemetryProvider) {
		savedTestNote = null;
		savedTestError = null;
		tested = provider;
		testSaved.mutate(provider);
	}

	let deleting = $state<TelemetryProvider | null>(null);
	const remove = useMutation((provider: TelemetryProvider) => telemetryApi.remove(provider.id), {
		onSuccess: (stored) => {
			deleting = null;
			if (editing?.id === stored.id) editing = null;
			changeNote = stored.warning ? { text: stored.warning, bad: true } : null;
			void providers.refetch();
			void servers.refetch();
		},
	});

	/** How many of the keys of a provider are set, as its answer says of each one. */
	function keysOf(provider: TelemetryProvider): string | null {
		const names = typeOf(provider.kind)?.key_fields;
		if (!names) return null;
		return names.length === 0
			? "None to set"
			: `${names.filter((name) => isSettingName(name) && provider.settings[name] === true).length} of ${names.length} set`;
	}

	const providerColumns: Column<TelemetryProvider>[] = [
		{ label: "Name", value: (provider) => provider.name, class: "font-medium" },
		{ label: "Backend", value: (provider) => labelOf(provider.kind) },
		{ label: "Signals", value: (provider) => provider.signals.join(" and ") },
		{ label: "Ships", value: (provider) => (provider.enabled ? "Yes" : "No") },
		{ label: "Keys", value: keysOf },
		{ label: "Created", value: (provider) => new Date(provider.created_at * 1000).toLocaleString() },
	];

	// ── The servers ──────────────────────────────────────────────────────

	const COLLECTOR: Record<TelemetryServer["status"], string> = {
		running: "Running",
		"not-running": "Not running",
		stopped: "None",
		unknown: "Not read",
	};
	/** A server of the table, with the `id` the shared table keys its rows by. */
	type ServerRow = TelemetryServer & { id: string };
	const serverRows = $derived<ServerRow[]>((servers.data ?? []).map((server) => ({ ...server, id: server.server_id })));

	const serverColumns: Column<ServerRow>[] = [
		{ label: "Server", value: (server) => server.name, class: "font-medium" },
		{ label: "Address", value: (server) => server.ip_address, class: "font-mono text-xs" },
		{ label: "Sends to", value: (server) => server.telemetry_provider_ids.map(nameOf).join(", ") },
		{ label: "Collector", value: (server) => COLLECTOR[server.status] },
		{ label: "Restarts", value: (server) => server.container?.restart_count ?? null },
		{ label: "Note", value: (server) => server.warning },
	];

	const enabledProviders = $derived((providers.data ?? []).filter((provider) => provider.enabled));

	let choosing = $state<ServerRow | null>(null);
	let chosen = $state<string[]>([]);
	let choiceNote = $state<Note | null>(null);

	function openChoice(server: ServerRow) {
		choosing = server;
		chosen = server.telemetry_provider_ids.filter((id) => enabledProviders.some((provider) => provider.id === id));
		choiceNote = server.warning ? { text: server.warning, bad: true } : null;
	}

	function toggle(id: string, on: boolean) {
		chosen = on ? [...chosen, id] : chosen.filter((kept) => kept !== id);
	}

	function serverOpen(): ServerRow {
		if (!choosing) throw new Error("No server is open.");
		return choosing;
	}

	/** What the answer of a change on a server says, and whether something in it did not go as asked. */
	function noteOf(server: TelemetryServer): Note | null {
		const said = [server.message ?? "", server.warning ?? ""].filter(Boolean).join(" ");
		return said ? { text: said, bad: server.warning !== null } : null;
	}

	const deploy = useMutation(
		(_v: void) => telemetryApi.deploy(serverOpen().server_id, chosen),
		{
			onSuccess: (stored) => {
				chosen = stored.telemetry_provider_ids;
				choiceNote = noteOf(stored);
				void servers.refetch();
			},
		},
	);
	const undeploy = useMutation(
		(_v: void) => telemetryApi.removeOnServer(serverOpen().server_id),
		{
			onSuccess: (stored) => {
				chosen = stored.telemetry_provider_ids;
				choiceNote = noteOf(stored);
				void servers.refetch();
			},
		},
	);
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<div>
					<h1 class="text-2xl font-semibold tracking-tight">Telemetry</h1>
					<p class="text-sm text-muted-foreground">
						Where the servers send what they measure and what their containers write, each from one collector Oxploy runs on it.
					</p>
				</div>
				<Button onclick={openCreate} disabled={showCreate || editing !== null}>
					<Plus class="size-4" />
					Add Provider
				</Button>
			</div>

			<div class="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
				<NumberTile icon={Waypoints} label="Providers" value={providers.data?.length ?? null} />
				<NumberTile icon={RadioTower} label="Shipping" value={shipping} />
				<NumberTile icon={SatelliteDish} label="Servers sending" value={sending} />
				<NumberTile icon={Activity} label="Collectors running" value={running} />
			</div>

			<h2 class="text-sm font-semibold">Providers</h2>
			{#if changeNote}
				<p role={changeNote.bad ? "alert" : "status"} class="text-sm {changeNote.bad ? 'text-destructive' : 'text-muted-foreground'}">
					{changeNote.text}
				</p>
			{/if}
			{#if tested}
				<p role="status" class="text-sm text-muted-foreground">Testing {tested.name}…</p>
			{:else if savedTestError}
				<p role="alert" class="text-sm text-destructive">{savedTestError}</p>
			{:else if savedTestNote}
				<p role="status" class="text-sm text-muted-foreground">{savedTestNote}</p>
			{/if}

			{#if showCreate || editing}
				<div class="max-w-xl border rounded-lg p-4 flex flex-col gap-3">
					{#if types.error}
						<p role="alert" class="text-sm text-destructive">The kinds of backend could not be read: {types.error}</p>
					{/if}
					<ResourceForm
						{fields}
						bind:values={values}
						title={editing ? `Edit ${editing.name}` : "Add a telemetry provider"}
						description="The keys are encrypted at rest and never shown again. Nothing is sent until a server is told to send to the provider."
						submitLabel="Save"
						pending={save.isPending}
						disabled={types.isLoading}
						error={save.error}
						fieldErrors={save.fields}
						onsubmit={(typed) => save.mutate(typed)}
					/>
					{#if save.isSuccess}
						<p role="status" class="text-sm text-emerald-600">Saved.</p>
					{/if}
					{#if test.error}
						<p role="alert" class="text-sm text-destructive">{test.error}</p>
					{:else if testNote}
						<p role="status" class="text-sm text-muted-foreground">{testNote}</p>
					{/if}
					<div class="flex items-center gap-2">
						{#if !editing}
							<Button
								variant="outline"
								size="sm"
								disabled={test.isPending || values.kind === "aws_cloudwatch"}
								title={values.kind === "aws_cloudwatch" ? "AWS CloudWatch cannot be tested from the panel yet" : undefined}
								onclick={() => {
									testNote = null;
									test.mutate();
								}}
							>
								<TestTubeDiagonal class="size-4" />
								{test.isPending ? "Testing…" : "Test these settings"}
							</Button>
						{/if}
						<Button
							variant="outline"
							size="sm"
							disabled={save.isPending || test.isPending}
							onclick={() => {
								showCreate = false;
								editing = null;
							}}
						>
							Close
						</Button>
					</div>
				</div>
			{/if}

			<ResourceTable
				columns={providerColumns}
				rows={providers.data}
				loading={providers.isLoading}
				error={providers.error}
				emptyText="No telemetry provider"
				onRetry={() => providers.refetch()}
			>
				{#snippet actions(provider)}
					{#if provider.kind !== "aws_cloudwatch"}
						<Button
							variant="ghost"
							size="sm"
							disabled={testSaved.isPending}
							onclick={() => testSavedOf(provider)}
						>
							{testSaved.isPending && tested?.id === provider.id ? "Testing…" : "Test"}
						</Button>
					{:else}
						<span class="px-2 text-xs text-muted-foreground" title="The CloudWatch Logs API takes a signed request alone, which the panel does not make yet">
							Cannot be tested
						</span>
					{/if}
					<Button variant="ghost" size="sm" onclick={() => openEdit(provider)}>Edit</Button>
					<Button
						variant="ghost"
						size="sm"
						class="text-destructive hover:text-destructive"
						onclick={() => (deleting = provider)}
						aria-label="Delete {provider.name}"
					>
						<Trash2 class="size-4" />
						Delete
					</Button>
				{/snippet}
			</ResourceTable>

			<h2 class="text-sm font-semibold">Servers</h2>
			{#if choosing}
				<form
					class="max-w-xl border rounded-lg p-4 flex flex-col gap-3"
					onsubmit={(event) => {
						event.preventDefault();
						deploy.mutate();
					}}
				>
					<h3 class="text-sm font-semibold">What {choosing.name} sends</h3>
					<p class="text-sm text-muted-foreground">
						The collector of the server is started again from the providers ticked, and reads the host and its containers. One AWS CloudWatch provider at most.
					</p>
					{#each enabledProviders as provider (provider.id)}
						<label class="flex items-center gap-2 text-sm font-normal">
							<input
								type="checkbox"
								class="accent-primary"
								checked={chosen.includes(provider.id)}
								onchange={(event) => toggle(provider.id, event.currentTarget.checked)}
							/>
							{provider.name}
							<span class="text-xs text-muted-foreground">{labelOf(provider.kind)}, {provider.signals.join(" and ")}</span>
						</label>
					{:else}
						<p class="text-sm text-muted-foreground">No provider ships. Turn one on above.</p>
					{/each}
					{#if deploy.error}
						<p role="alert" class="text-sm text-destructive">{deploy.error}</p>
					{/if}
					{#if undeploy.error}
						<p role="alert" class="text-sm text-destructive">{undeploy.error}</p>
					{/if}
					{#if choiceNote}
						<p role={choiceNote.bad ? "alert" : "status"} class="text-sm {choiceNote.bad ? 'text-destructive' : 'text-muted-foreground'}">
							{choiceNote.text}
						</p>
					{/if}
					<div class="flex flex-wrap items-center gap-2">
						<Button type="submit" disabled={deploy.isPending || undeploy.isPending || chosen.length === 0}>
							{deploy.isPending ? "Saving…" : "Save and run the collector"}
						</Button>
						<Button
							variant="outline"
							type="button"
							class="text-destructive hover:text-destructive"
							disabled={deploy.isPending || undeploy.isPending}
							onclick={() => undeploy.mutate()}
						>
							<Trash2 class="size-4" />
							{undeploy.isPending ? "Removing…" : "Remove the collector"}
						</Button>
						<Button
							variant="outline"
							disabled={deploy.isPending || undeploy.isPending}
							type="button"
							onclick={() => (choosing = null)}
						>
							Close
						</Button>
					</div>
				</form>
			{/if}
			<p class="text-xs text-muted-foreground">
				Each server is asked about its collector when the table is read, so the table waits for a server that cannot be reached.
			</p>
			<ResourceTable
				columns={serverColumns}
				rows={serverRows}
				loading={servers.isLoading}
				error={servers.error}
				emptyText="No server"
				onRetry={() => servers.refetch()}
			>
				{#snippet actions(server)}
					<Button variant="ghost" size="sm" onclick={() => openChoice(server)}>Choose</Button>
				{/snippet}
			</ResourceTable>
		</div>
	</Card>
</div>

<Dialog open={deleting !== null} onOpenChange={(open) => { if (!open) deleting = null; }}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Delete Telemetry Provider</DialogTitle>
			<DialogDescription>
				Are you sure you want to remove "{deleting?.name}"? Its keys are forgotten, and the servers that sent to it send to the rest, or to none.
			</DialogDescription>
		</DialogHeader>
		{#if remove.error}
			<p role="alert" class="text-sm text-destructive">{remove.error}</p>
		{/if}
		<DialogFooter>
			<DialogClose>
				<Button variant="outline" disabled={remove.isPending}>Cancel</Button>
			</DialogClose>
			<Button
				variant="destructive"
				disabled={remove.isPending}
				onclick={() => deleting && remove.mutate(deleting)}
			>
				{remove.isPending ? "Deleting…" : "Delete"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
