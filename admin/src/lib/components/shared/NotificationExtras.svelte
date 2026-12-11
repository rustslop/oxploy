<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import {
		digestApi,
		notificationsApi,
		notificationRoutesApi,
		type Notification,
		type NotificationRoute,
	} from "$lib/api/client";
	import ResourceForm, { type Field } from "./ResourceForm.svelte";
	import ResourceTable, { type Column } from "./ResourceTable.svelte";
	import TypedConfirm from "./TypedConfirm.svelte";
	import { Button } from "$lib/components/ui/button";

	// What the Notifications page still lacked (P17.S23): the weekly digest, the routing rules
	// with their coverage report, and a test of every channel at once. One table and one form
	// each, from the shared components.
	let { channels }: { channels: Notification[] } = $props();

	const section = "flex flex-col gap-3 rounded-lg border p-4";

	// ── Test every channel ───────────────────────────────────────────────

	let testAllResult = $state<{ total: number; sent: number; failed: number } | null>(null);
	const testAllMut = useMutation(() => notificationsApi.testAll(), { onSuccess: (r) => (testAllResult = r) });

	// ── Weekly digest ────────────────────────────────────────────────────

	const digestSettings = useQuery(() => digestApi.settings());
	type DigestValues = { enabled: boolean; cron_expression: string };
	const digestFields: Field<DigestValues>[] = [
		{ kind: "toggle", name: "enabled", label: "Send the weekly digest" },
		{ kind: "text", name: "cron_expression", label: "Cron expression", placeholder: "0 9 * * 1", help: "When the digest is sent, as a cron expression." },
	];
	let digestValues = $state<DigestValues | null>(null);
	let digestPrimed = $state(false);
	$effect(() => {
		if (digestSettings.data && !digestPrimed) {
			digestPrimed = true;
			digestValues = { enabled: digestSettings.data.enabled, cron_expression: digestSettings.data.cron_expression };
		}
	});
	const saveDigestMut = useMutation((v: DigestValues) => digestApi.updateSettings(v), {
		onSuccess: (saved) => {
			digestValues = { enabled: saved.enabled, cron_expression: saved.cron_expression };
		},
	});
	let previewDigest = $state<import("$lib/api/client").WeeklyDigest | null>(null);
	const previewMut = useMutation(() => digestApi.preview(), { onSuccess: (r) => (previewDigest = r) });
	let sendDigestResult = $state<{ sent: boolean; subscribed: number; delivered: number } | null>(null);
	const sendDigestMut = useMutation(() => digestApi.sendNow(), {
		onSuccess: (r) => {
			sendDigestResult = r;
			void digestSettings.refetch();
		},
	});

	// ── Routing rules and coverage ───────────────────────────────────────

	const routes = useQuery(() => notificationRoutesApi.list());
	const coverage = useQuery(() => notificationRoutesApi.coverage());
	function refetchRoutes() {
		void routes.refetch();
		void coverage.refetch();
	}

	const routeColumns: Column<NotificationRoute>[] = [
		{ label: "Name", value: (row) => row.name, class: "font-medium" },
		{ label: "On", value: (row) => (row.enabled ? "Yes" : "No") },
		{ label: "Events", value: (row) => (row.match_all_events ? "all" : row.events.join(", ")) },
		{ label: "Severity", value: (row) => row.min_severity + "–" + row.max_severity },
		{ label: "Channels", value: (row) => row.channel_ids.length },
	];

	type RouteValues = {
		name: string;
		enabled: boolean;
		match_all_events: boolean;
		events: string[];
		min_severity: string;
		max_severity: string;
		channel_ids: string[];
	};
	const emptyRoute: RouteValues = {
		name: "",
		enabled: true,
		match_all_events: false,
		events: [],
		min_severity: "",
		max_severity: "",
		channel_ids: [],
	};
	const severityOptions = [
		{ value: "", label: "Any" },
		{ value: "info", label: "Info" },
		{ value: "warn", label: "Warn" },
		{ value: "error", label: "Error" },
	];
	const routeFields: Field<RouteValues>[] = [
		{ kind: "text", name: "name", label: "Name", required: true },
		{ kind: "toggle", name: "enabled", label: "Enabled" },
		{ kind: "toggle", name: "match_all_events", label: "Every event" },
		{ kind: "list", name: "events", label: "Events", help: "One event name per line, when not every event." },
		{ kind: "select", name: "min_severity", label: "Lowest severity", options: severityOptions },
		{ kind: "select", name: "max_severity", label: "Highest severity", options: severityOptions },
		{ kind: "list", name: "channel_ids", label: "Channel ids", help: "One channel id per line." },
	];
	let routeValues = $state<RouteValues>({ ...emptyRoute });
	let editingRouteId = $state<string | null>(null);

	function editRoute(route: NotificationRoute) {
		editingRouteId = route.id;
		routeValues = {
			name: route.name,
			enabled: route.enabled,
			match_all_events: route.match_all_events,
			events: [...route.events],
			min_severity: route.min_severity,
			max_severity: route.max_severity,
			channel_ids: [...route.channel_ids],
		};
	}
	function resetRouteForm() {
		editingRouteId = null;
		routeValues = { ...emptyRoute };
	}

	const saveRouteMut = useMutation(
		(v: RouteValues) => {
			const body = {
				name: v.name.trim(),
				enabled: v.enabled,
				match_all_events: v.match_all_events,
				events: v.events.map((entry) => entry.trim()).filter(Boolean),
				min_severity: v.min_severity || undefined,
				max_severity: v.max_severity || undefined,
				channel_ids: v.channel_ids.map((entry) => entry.trim()).filter(Boolean),
			};
			return editingRouteId ? notificationRoutesApi.update(editingRouteId, body) : notificationRoutesApi.create(body);
		},
		{
			onSuccess: () => {
				resetRouteForm();
				refetchRoutes();
			},
		},
	);

	let routeToDelete = $state<NotificationRoute | null>(null);
	const deleteRouteMut = useMutation((id: string) => notificationRoutesApi.delete(id), {
		onSuccess: () => {
			routeToDelete = null;
			refetchRoutes();
		},
	});
</script>

<section class={section} aria-labelledby="test-all-channels">
	<h2 id="test-all-channels" class="text-sm font-semibold">Every channel</h2>
	<div>
		<Button variant="outline" size="sm" disabled={testAllMut.isPending} onclick={() => testAllMut.mutate()}>
			{testAllMut.isPending ? "Sending…" : "Test all channels"}
		</Button>
	</div>
	{#if testAllResult}
		<p role="status" class="text-sm text-muted-foreground">
			Sent to {testAllResult.sent} of {testAllResult.total} channel(s); {testAllResult.failed} failed.
		</p>
	{/if}
	{#if testAllMut.error}<p role="alert" class="text-sm text-destructive">{testAllMut.error}</p>{/if}
</section>

<section class={section} aria-labelledby="weekly-digest">
	<h2 id="weekly-digest" class="text-sm font-semibold">Weekly digest</h2>
	{#if digestSettings.error}
		<p role="alert" class="text-sm text-destructive">{digestSettings.error}</p>
	{:else if digestSettings.data}
		<p class="text-sm text-muted-foreground">Last sent: {digestSettings.data.last_sent_at ?? "never"}.</p>
	{/if}
	{#if digestValues}
		<ResourceForm
			class="max-w-md"
			fields={digestFields}
			bind:values={digestValues}
			submitLabel="Save digest settings"
			pending={saveDigestMut.isPending}
			error={saveDigestMut.error}
			fieldErrors={saveDigestMut.fields}
			onsubmit={(v) => saveDigestMut.mutate(v)}
		/>
	{/if}
	<div class="flex flex-wrap items-center gap-2">
		<Button variant="outline" size="sm" disabled={previewMut.isPending} onclick={() => previewMut.mutate()}>Preview the digest</Button>
		<Button variant="outline" size="sm" disabled={sendDigestMut.isPending} onclick={() => sendDigestMut.mutate()}>
			{sendDigestMut.isPending ? "Sending…" : "Send now"}
		</Button>
	</div>
	{#if previewDigest}
		{@const digest = previewDigest}
		<p role="status" class="text-sm text-muted-foreground">
			{digest.deployments.total} deployments ({digest.deployments.succeeded} succeeded, {digest.deployments.failed} failed),
			{digest.backups.total} backups, {digest.alerts.opened} alerts opened ({digest.alerts.currently_open} still open),
			{digest.servers.total} servers ({digest.servers.unreachable} unreachable) — {digest.window_start} to {digest.window_end}.
		</p>
	{/if}
	{#if previewMut.error}<p role="alert" class="text-sm text-destructive">{previewMut.error}</p>{/if}
	{#if sendDigestResult}
		<p role="status" class="text-sm text-muted-foreground">
			Sent: {sendDigestResult.sent ? "yes" : "no"} to {sendDigestResult.delivered} of {sendDigestResult.subscribed} subscribed channel(s).
		</p>
	{/if}
	{#if sendDigestMut.error}<p role="alert" class="text-sm text-destructive">{sendDigestMut.error}</p>{/if}
</section>

<section class={section} aria-labelledby="notification-routes">
	<h2 id="notification-routes" class="text-sm font-semibold">Routing rules</h2>
	<p class="text-sm text-muted-foreground">
		A rule sends the events it matches to its channels alone.
		{#if channels.length > 0}
			Channels: {channels.map((channel) => channel.name + " (" + channel.id + ")").join(", ")}.
		{/if}
	</p>
	{#if coverage.error}
		<p role="alert" class="text-sm text-destructive">{coverage.error}</p>
	{:else if coverage.data}
		<p class="text-sm text-muted-foreground">
			{coverage.data.routed_count} of {coverage.data.total_events} events reach a channel
			{#if coverage.data.unrouted_events.length > 0}
				; these reach none: {coverage.data.unrouted_events.join(", ")}.
			{:else}.
			{/if}
		</p>
	{/if}
	<ResourceTable columns={routeColumns} rows={routes.data} loading={routes.isLoading} error={routes.error} emptyText="No routing rule yet." onRetry={() => routes.refetch()}>
		{#snippet actions(route)}
			<Button variant="outline" size="sm" onclick={() => editRoute(route)}>Edit</Button>
			<Button variant="ghost" size="sm" class="text-destructive hover:text-destructive" onclick={() => (routeToDelete = route)}>Delete</Button>
		{/snippet}
	</ResourceTable>
	<ResourceForm
		class="max-w-md"
		fields={routeFields}
		bind:values={routeValues}
		title={editingRouteId ? "Edit routing rule" : "New routing rule"}
		submitLabel={editingRouteId ? "Save rule" : "Make rule"}
		pending={saveRouteMut.isPending}
		error={saveRouteMut.error}
		fieldErrors={saveRouteMut.fields}
		onsubmit={(v) => saveRouteMut.mutate(v)}
		oncancel={editingRouteId ? resetRouteForm : undefined}
	/>
	<TypedConfirm
		open={routeToDelete !== null}
		title="Delete this routing rule?"
		description="Events it matched go by the channel flags alone again."
		expected={routeToDelete?.name ?? ""}
		confirmLabel="Delete rule"
		pending={deleteRouteMut.isPending}
		error={deleteRouteMut.error}
		onconfirm={() => routeToDelete && deleteRouteMut.mutate(routeToDelete.id)}
		onopenchange={(open) => { if (!open) routeToDelete = null; }}
	/>
</section>