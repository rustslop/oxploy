<script lang="ts">
	import { untrack } from "svelte";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Activity, Eye } from "lucide-svelte";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import NumberTile from "$lib/components/shared/NumberTile.svelte";
	import {
		observabilityApi,
		projectsApi,
		type ObsAlarm,
		type ObsCronMonitor,
		type ObsDashboard,
		type ObsErrorGroup,
		type ObsMonitor,
		type ObsSettings,
		type ObsTraceRow,
	} from "$lib/api/client";

	let projectId = $state("");
	let logQuery = $state("");
	const projectsQuery = useQuery(() => projectsApi.list());
	$effect(() => {
		if (!projectId && projectsQuery.data && projectsQuery.data.length > 0) {
			projectId = projectsQuery.data[0].id;
		}
	});

	const settingsQuery = useQuery(() => observabilityApi.settings(projectId));
	const tracesQuery = useQuery(() => observabilityApi.traces(projectId));
	const errorsQuery = useQuery(() => observabilityApi.errors(projectId));
	const analyticsQuery = useQuery(() => observabilityApi.analytics(projectId));
	const monitorsQuery = useQuery(() => observabilityApi.monitors(projectId));
	const cronQuery = useQuery(() => observabilityApi.cronMonitors(projectId));
	const alarmsQuery = useQuery(() => observabilityApi.alarms(projectId));
	const logsQuery = useQuery(() => observabilityApi.logs(projectId, logQuery));
	const revenueQuery = useQuery(() => observabilityApi.revenue(projectId));
	const dashboardsQuery = useQuery(() => observabilityApi.dashboards(projectId));

	// useQuery fetches once on mount, so refetch every panel when the project changes.
	let refreshedFor = $state("");
	$effect(() => {
		if (!projectId || refreshedFor === projectId) return;
		refreshedFor = projectId;
		untrack(() => {
			void settingsQuery.refetch();
			void tracesQuery.refetch();
			void errorsQuery.refetch();
			void analyticsQuery.refetch();
			void monitorsQuery.refetch();
			void cronQuery.refetch();
			void alarmsQuery.refetch();
			void logsQuery.refetch();
			void revenueQuery.refetch();
		});
	});

	let form = $state<ObsSettings | null>(null);
	$effect(() => {
		if (settingsQuery.data) form = { ...settingsQuery.data };
	});
	let freshKey = $state<string | null>(null);
	let note = $state<string | null>(null);
	let dashboardName = $state("");
	let dashboardDefinition = $state('{ "panels": [] }');
	let loadedDashboard = $state<ObsDashboard | null>(null);

	const saveMut = useMutation(
		() => {
			if (!form) throw new Error("No settings loaded.");
			return observabilityApi.updateSettings(projectId, {
				enabled: form.enabled,
				otel_enabled: form.otel_enabled,
				analytics_enabled: form.analytics_enabled,
				error_tracking_enabled: form.error_tracking_enabled,
				replay_enabled: form.replay_enabled,
				revenue_enabled: form.revenue_enabled,
				log_search_enabled: form.log_search_enabled,
				monthly_budget_bytes: form.monthly_budget_bytes,
				retention_days: form.retention_days,
				replay_retention_days: form.replay_retention_days,
				mask_replay: form.mask_replay,
				hash_ips: form.hash_ips,
				filter_bots: form.filter_bots,
				revenue_provider: form.revenue_provider,
			});
		},
		{
			onSuccess: (result) => {
				if (result.ingest_key) freshKey = result.ingest_key;
				note = "Settings saved.";
				settingsQuery.refetch();
			},
			onError: (e) => (note = e),
		},
	);
	const rotateMut = useMutation(
		() => observabilityApi.updateSettings(projectId, { rotate_key: true }),
		{
			onSuccess: (result) => {
				if (result.ingest_key) freshKey = result.ingest_key;
				note = "Ingest key rotated. The old key no longer works.";
				settingsQuery.refetch();
			},
			onError: (e) => (note = e),
		},
	);

	let monitorName = $state("");
	let monitorUrl = $state("");
	let monitorThreshold = $state(1);
	const createMonitorMut = useMutation(
		() =>
			observabilityApi.createMonitor(projectId, {
				name: monitorName.trim(),
				url: monitorUrl.trim(),
				interval_secs: 60,
				failure_threshold: Number(monitorThreshold),
			}),
		{
			onSuccess: () => {
				monitorName = "";
				monitorUrl = "";
				monitorsQuery.refetch();
			},
			onError: (e) => (note = e),
		},
	);

	let cronName = $state("");
	let cronSlug = $state("");
	let cronInterval = $state(3600);
	let cronSeverity = $state("warning");
	const createCronMut = useMutation(
		() =>
			observabilityApi.createCronMonitor(projectId, {
				name: cronName.trim(),
				slug: cronSlug.trim(),
				expected_interval_secs: Number(cronInterval),
				severity: cronSeverity,
			}),
		{
			onSuccess: () => {
				cronName = "";
				cronSlug = "";
				cronQuery.refetch();
			},
			onError: (e) => (note = e),
		},
	);

	const createDashboardMut = useMutation(
		() => {
			let def: Record<string, unknown>;
			try {
				def = JSON.parse(dashboardDefinition);
			} catch {
				throw new Error("Definition must be valid JSON.");
			}
			return observabilityApi.createDashboard(projectId, { name: dashboardName.trim(), definition: def });
		},
		{
			onSuccess: (row) => {
				note = "Dashboard saved.";
				loadedDashboard = row;
				dashboardName = "";
				dashboardsQuery.refetch();
			},
			onError: (e) => (note = e),
		},
	);

	type TraceRow = ObsTraceRow & { id: string };
	const traceColumns: Column<TraceRow>[] = [
		{ label: "Name", value: (r) => r.name },
		{ label: "Service", value: (r) => r.service_name },
		{ label: "Spans", value: (r) => r.span_count },
		{ label: "Duration", value: (r) => `${Math.round(r.duration_ns / 1000)}µs`, class: "font-mono text-xs" },
		{ label: "Error", value: (r) => (r.has_error ? "yes" : "") },
		{ label: "AI call", value: (r) => (r.has_genai ? "gen_ai" : "") },
		{ label: "Model", value: (r) => r.genai_model ?? "" },
		{ label: "Tokens", value: (r) => (r.genai_total_tokens != null ? String(r.genai_total_tokens) : "") },
		{ label: "Cost", value: (r) => (r.genai_cost != null ? String(r.genai_cost) : "") },
	];
	const errorColumns: Column<ObsErrorGroup>[] = [
		{ label: "Error", value: (r) => r.title },
		{ label: "Where", value: (r) => r.culprit, class: "font-mono text-xs" },
		{ label: "Count", value: (r) => r.count },
		{ label: "Status", value: (r) => r.status },
	];
	const monitorColumns: Column<ObsMonitor>[] = [
		{ label: "Monitor", value: (r) => r.name },
		{ label: "URL", value: (r) => r.url, class: "font-mono text-xs" },
		{ label: "Status", value: (r) => r.last_status },
		{ label: "Code", value: (r) => r.last_status_code },
		{ label: "Alarm after", value: (r) => r.failure_threshold },
	];
	const cronColumns: Column<ObsCronMonitor>[] = [
		{ label: "Job", value: (r) => r.name },
		{ label: "Check-in path", value: (r) => r.checkin_path, class: "font-mono text-xs" },
		{ label: "Status", value: (r) => r.last_status },
		{ label: "Severity", value: (r) => r.severity },
	];
	const alarmColumns: Column<ObsAlarm>[] = [
		{ label: "Alarm", value: (r) => r.name },
		{ label: "Kind", value: (r) => r.kind },
		{ label: "Severity", value: (r) => r.severity },
		{ label: "Status", value: (r) => r.status },
		{ label: "Message", value: (r) => r.message },
	];
	const selectClass =
		"dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 rounded-lg border bg-transparent px-2.5 py-1 text-base outline-none md:text-sm";
	const settings = $derived(settingsQuery.data);
	const totals = $derived(analyticsQuery.data?.totals);
	const revenueTotal = $derived(
		settingsQuery.data
			? Object.entries(revenueQuery.data?.totals_by_currency ?? {})
					.map(([cur, cents]) => `${cur.toUpperCase()} ${(cents / 100).toFixed(2)}`)
					.join(", ")
			: "",
	);
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex items-center gap-2.5">
				<Eye class="size-5 text-muted-foreground" />
				<div>
					<h1 class="text-3xl font-semibold tracking-tight">Observability</h1>
					<p class="text-sm text-muted-foreground mt-0.5">
						Traces, errors, web analytics, uptime and revenue for a project — off until you turn it on.
					</p>
				</div>
			</div>

			<div class="flex flex-wrap items-end gap-3">
				<div class="flex flex-col gap-1">
					<Label for="obs-project">Project</Label>
					<select id="obs-project" class={selectClass} bind:value={projectId}>
						{#each projectsQuery.data ?? [] as p (p.id)}
							<option value={p.id}>{p.name}</option>
						{/each}
					</select>
				</div>
				<Button variant="outline" size="sm" onclick={() => { settingsQuery.refetch(); tracesQuery.refetch(); errorsQuery.refetch(); analyticsQuery.refetch(); monitorsQuery.refetch(); cronQuery.refetch(); alarmsQuery.refetch(); logsQuery.refetch(); revenueQuery.refetch(); dashboardsQuery.refetch(); }}>
					Refresh
				</Button>
				{#if note}<span class="text-xs text-muted-foreground">{note}</span>{/if}
			</div>

			{#if form}
				<section class="flex flex-col gap-3">
					<h2 class="text-lg font-semibold">Collection</h2>
					<div class="flex flex-wrap gap-4 text-sm">
						<label class="flex items-center gap-2"><input type="checkbox" bind:checked={form.enabled} /> On</label>
						<label class="flex items-center gap-2"><input type="checkbox" bind:checked={form.otel_enabled} /> OpenTelemetry trace / metrics / logs</label>
						<label class="flex items-center gap-2"><input type="checkbox" bind:checked={form.error_tracking_enabled} /> Error tracking (Sentry)</label>
						<label class="flex items-center gap-2"><input type="checkbox" bind:checked={form.analytics_enabled} /> Web analytics</label>
						<label class="flex items-center gap-2"><input type="checkbox" bind:checked={form.replay_enabled} /> Session replay</label>
						<label class="flex items-center gap-2"><input type="checkbox" bind:checked={form.log_search_enabled} /> Log search</label>
						<label class="flex items-center gap-2"><input type="checkbox" bind:checked={form.revenue_enabled} /> Revenue webhooks</label>
					</div>
					<div class="flex flex-wrap gap-4 text-sm">
						<label class="flex items-center gap-2"><input type="checkbox" bind:checked={form.mask_replay} /> Mask replay input</label>
						<label class="flex items-center gap-2"><input type="checkbox" bind:checked={form.hash_ips} /> Hash visitor IPs</label>
						<label class="flex items-center gap-2"><input type="checkbox" bind:checked={form.filter_bots} /> Filter bots</label>
					</div>
					<div class="flex flex-wrap items-end gap-3">
						<div class="flex flex-col gap-1">
							<Label for="obs-budget">Monthly ingest budget (bytes)</Label>
							<Input id="obs-budget" type="number" bind:value={form.monthly_budget_bytes} />
						</div>
						<div class="flex flex-col gap-1">
							<Label for="obs-retention">Retention (days)</Label>
							<Input id="obs-retention" type="number" bind:value={form.retention_days} />
						</div>
						<div class="flex flex-col gap-1">
							<Label for="obs-replay-retention">Replay retention (days)</Label>
							<Input id="obs-replay-retention" type="number" bind:value={form.replay_retention_days} />
						</div>
						<Button size="sm" onclick={() => saveMut.mutate(undefined)} disabled={saveMut.isPending}>
							{saveMut.isPending ? "Saving…" : "Save"}
						</Button>
						<Button variant="outline" size="sm" onclick={() => rotateMut.mutate(undefined)} disabled={rotateMut.isPending}>
							Rotate ingest key
						</Button>
					</div>
					<p class="text-xs text-muted-foreground">
						Used this month: {form.ingest_bytes_month} bytes · dropped: {form.dropped_events}
					</p>
					{#if freshKey ?? settings?.ingest_key}
						<p class="text-xs">
							Ingest key (shown once — copy it now):
							<code class="font-mono">{freshKey ?? settings?.ingest_key}</code>
						</p>
					{/if}
					<p class="text-xs text-muted-foreground font-mono break-all">
						OTLP: OTEL_EXPORTER_OTLP_ENDPOINT=/api/v1/ingest/{settings?.id}/v1 · Sentry DSN:
						http://key@host/api/v1/api/{settings?.id} · Analytics script:
						&lt;script src="/api/v1/ingest/{settings?.id}/analytics.js?key=KEY"&gt;&lt;/script&gt;
					</p>
				</section>
			{/if}

			<section class="grid grid-cols-2 md:grid-cols-4 gap-3">
				<NumberTile label="Visitors (30d)" value={totals?.visitors} icon={Activity} detail={totals ? `${totals.pageviews} pageviews` : null} />
				<NumberTile label="Sessions" value={totals?.sessions} />
				<NumberTile label="Error groups" value={errorsQuery.data?.groups.length} detail="unresolved first" />
				<NumberTile label="Revenue" value={revenueTotal || "—"} detail={revenueQuery.data ? `${revenueQuery.data.count} events` : null} />
			</section>

			<section class="flex flex-col gap-2">
				<h2 class="text-lg font-semibold">Traces</h2>
				<ResourceTable columns={traceColumns} rows={tracesQuery.data ? tracesQuery.data.traces.map((t) => ({ ...t, id: t.trace_id })) : null} loading={tracesQuery.isLoading} error={tracesQuery.error} emptyText="No traces yet. Send one with an OpenTelemetry SDK." onRetry={() => tracesQuery.refetch()} />
			</section>

			<section class="flex flex-col gap-2">
				<h2 class="text-lg font-semibold">Errors</h2>
				<ResourceTable
					columns={errorColumns}
					rows={errorsQuery.data?.groups ?? null}
					loading={errorsQuery.isLoading}
					error={errorsQuery.error}
					emptyText="No errors yet. Point a Sentry SDK at this project."
					onRetry={() => errorsQuery.refetch()}
				>
					{#snippet actions(row: ObsErrorGroup)}
						<Button variant="outline" size="sm" onclick={() => observabilityApi.updateErrorGroup(projectId, row.id, "resolved").then(() => errorsQuery.refetch())}>
							Resolve
						</Button>
					{/snippet}
				</ResourceTable>
			</section>

			<section class="flex flex-col gap-2">
				<h2 class="text-lg font-semibold">Log search</h2>
				<div class="flex items-center gap-2">
					<Input class="max-w-sm" placeholder="Search log bodies…" bind:value={logQuery} onkeydown={(e) => { if (e.key === "Enter") logsQuery.refetch(); }} />
					<Button variant="outline" size="sm" onclick={() => logsQuery.refetch()}>Search</Button>
				</div>
				<ResourceTable
					columns={[
						{ label: "Severity", value: (r: { severity_text: string }) => r.severity_text },
						{ label: "Body", value: (r: { body: string }) => r.body },
						{ label: "Service", value: (r: { service_name: string | null }) => r.service_name },
					]}
					rows={logsQuery.data?.logs ?? null}
					loading={logsQuery.isLoading}
					error={logsQuery.error}
					emptyText="No logs yet."
					onRetry={() => logsQuery.refetch()}
				/>
			</section>

			<section class="flex flex-col gap-2">
				<h2 class="text-lg font-semibold">Uptime monitors</h2>
				<div class="flex flex-wrap items-end gap-3">
					<div class="flex flex-col gap-1">
						<Label for="obs-monitor-name">Name</Label>
						<Input id="obs-monitor-name" bind:value={monitorName} />
					</div>
					<div class="flex flex-col gap-1">
						<Label for="obs-monitor-url">URL</Label>
						<Input id="obs-monitor-url" class="w-72" placeholder="https://example.com/health" bind:value={monitorUrl} />
					</div>
					<div class="flex flex-col gap-1">
						<Label for="obs-monitor-threshold">Failures before alarm</Label>
						<Input id="obs-monitor-threshold" type="number" min="1" max="10" class="w-24" bind:value={monitorThreshold} />
					</div>
					<Button size="sm" onclick={() => createMonitorMut.mutate(undefined)} disabled={createMonitorMut.isPending || !monitorName || !monitorUrl}>
						Add monitor
					</Button>
				</div>
				<ResourceTable
					columns={monitorColumns}
					rows={monitorsQuery.data?.monitors ?? null}
					loading={monitorsQuery.isLoading}
					error={monitorsQuery.error}
					emptyText="No uptime monitors yet."
					onRetry={() => monitorsQuery.refetch()}
				>
					{#snippet actions(row: ObsMonitor)}
						<Button variant="outline" size="sm" onclick={() => observabilityApi.checkMonitor(projectId, row.id).then(() => monitorsQuery.refetch())}>
							Check now
						</Button>
					{/snippet}
				</ResourceTable>
			</section>

			<section class="flex flex-col gap-2">
				<h2 class="text-lg font-semibold">Cron monitors</h2>
				<div class="flex flex-wrap items-end gap-3">
					<div class="flex flex-col gap-1">
						<Label for="obs-cron-name">Name</Label>
						<Input id="obs-cron-name" bind:value={cronName} />
					</div>
					<div class="flex flex-col gap-1">
						<Label for="obs-cron-slug">Slug</Label>
						<Input id="obs-cron-slug" bind:value={cronSlug} />
					</div>
					<div class="flex flex-col gap-1">
						<Label for="obs-cron-interval">Seconds between check-ins</Label>
						<Input id="obs-cron-interval" type="number" min="1" class="w-32" bind:value={cronInterval} />
					</div>
					<div class="flex flex-col gap-1">
						<Label for="obs-cron-severity">Alarm severity</Label>
						<select id="obs-cron-severity" class={selectClass} bind:value={cronSeverity}>
							<option value="info">Info</option>
							<option value="warning">Warning</option>
							<option value="error">Error</option>
						</select>
					</div>
					<Button size="sm" onclick={() => createCronMut.mutate(undefined)} disabled={createCronMut.isPending || !cronName || !cronSlug}>
						Add cron monitor
					</Button>
				</div>
				<ResourceTable
					columns={cronColumns}
					rows={cronQuery.data?.cron_monitors ?? null}
					loading={cronQuery.isLoading}
					error={cronQuery.error}
					emptyText="No cron monitors yet."
					onRetry={() => cronQuery.refetch()}
				/>
			</section>

			<section class="flex flex-col gap-2">
				<h2 class="text-lg font-semibold">Saved dashboards</h2>
				<div class="flex flex-wrap items-end gap-3">
					<div class="flex flex-col gap-1">
						<Label for="obs-dash-name">Name</Label>
						<Input id="obs-dash-name" bind:value={dashboardName} placeholder="My dashboard" />
					</div>
					<div class="flex flex-col gap-1">
						<Label for="obs-dash-def">Definition (JSON)</Label>
						<Input id="obs-dash-def" class="w-96 font-mono text-xs" bind:value={dashboardDefinition} />
					</div>
					<Button size="sm" onclick={() => createDashboardMut.mutate(undefined)} disabled={createDashboardMut.isPending || !dashboardName.trim()}>
						Save dashboard
					</Button>
				</div>
				<ResourceTable
					columns={[
						{ label: "Name", value: (r: ObsDashboard) => r.name },
						{ label: "Created", value: (r: ObsDashboard) => r.created_at },
					]}
					rows={dashboardsQuery.data?.dashboards ?? null}
					loading={dashboardsQuery.isLoading}
					error={dashboardsQuery.error}
					emptyText="No saved dashboards yet."
					onRetry={() => dashboardsQuery.refetch()}
				>
					{#snippet actions(row: ObsDashboard)}
						<Button variant="outline" size="sm" onclick={() => { loadedDashboard = row; note = "Dashboard loaded."; }}>
							Load
						</Button>
						<Button variant="outline" size="sm" onclick={() => observabilityApi.deleteDashboard(projectId, row.id).then(() => { if (loadedDashboard?.id === row.id) loadedDashboard = null; dashboardsQuery.refetch(); })}>
							Delete
						</Button>
					{/snippet}
				</ResourceTable>
				{#if loadedDashboard}
					<div class="rounded-lg border p-3 flex flex-col gap-1">
						<p class="text-sm font-medium">Loaded: {loadedDashboard.name}</p>
						<pre class="text-xs font-mono whitespace-pre-wrap break-all" data-testid="loaded-dashboard-definition">{JSON.stringify(loadedDashboard.definition, null, 2)}</pre>
					</div>
				{/if}
			</section>

			<section class="flex flex-col gap-2">
				<h2 class="text-lg font-semibold">Alarms</h2>
				<ResourceTable
					columns={alarmColumns}
					rows={alarmsQuery.data?.alarms ?? null}
					loading={alarmsQuery.isLoading}
					error={alarmsQuery.error}
					emptyText="No alarms."
					onRetry={() => alarmsQuery.refetch()}
				>
					{#snippet actions(row: ObsAlarm)}
						{#if row.status === "firing"}
							<Button variant="outline" size="sm" onclick={() => observabilityApi.silenceAlarm(projectId, row.id).then(() => alarmsQuery.refetch())}>
								Silence 1h
							</Button>
						{/if}
					{/snippet}
				</ResourceTable>
			</section>
		</div>
	</Card>
</div>