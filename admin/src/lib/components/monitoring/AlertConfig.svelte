<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/ (alert configuration panel)
  //! Pattern references:
  //!   - dokploy/apps/dokploy/components/dashboard/monitoring/free/container/show-free-container-monitoring.tsx (Card layout)
  //!   - dokploy/apps/dokploy/components/dashboard/settings/cluster/registry/show-registry.tsx (list + add pattern)
  //!   - Oxploy: admin/src/lib/components/server/DockerCleanup.svelte (config panel pattern)
  //!   - Oxploy: admin/src/lib/components/shared/DeleteDialog.svelte (delete confirmation)
  //!   - Oxploy: admin/src/lib/components/shared/EmptyState.svelte (empty state)

  AlertConfig — alert configuration panel showing all configured alert rules
  with ability to create, edit, pause/resume, and delete rules.
  Visual parity: matches Dokploy's monitoring card layout — same rounded-xl
  bg-background wrapper, same header with title + description, same Card
  for each alert rule with flex-row layout and action buttons.

  Props:
    serverId — optional server ID context for filtering/creating alerts
    applicationId — optional application ID context for filtering/creating alerts
-->

<script lang="ts">
	import {
		useAlertRules,
		useDeleteAlertRule,
		usePauseAlertRule,
		useResumeAlertRule,
		type AlertRule,
		type AlertMetric,
		type AlertAction,
		type AlertSeverity,
		type AlertRuleState,
	} from "$lib/api/queries/monitoring";
	import { Button } from "$lib/components/ui/button";
	import { Badge } from "$lib/components/ui/badge";
	import { Card, CardContent, CardHeader, CardTitle, CardDescription } from "$lib/components/ui/card";
	import { Spinner } from "$lib/components/shared";
	import DeleteDialog from "$lib/components/shared/DeleteDialog.svelte";
	import AlertForm from "./AlertForm.svelte";
	import { cn } from "$lib/utils.js";
	import AlertTriangle from "@lucide/svelte/icons/alert-triangle";
	import Bell from "@lucide/svelte/icons/bell";
	import BellOff from "@lucide/svelte/icons/bell-off";
	import CheckCircle from "@lucide/svelte/icons/check-circle";
	import Edit from "@lucide/svelte/icons/edit";
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import Pause from "@lucide/svelte/icons/pause";
	import Play from "@lucide/svelte/icons/play";
	import Plus from "@lucide/svelte/icons/plus";
	import RefreshCw from "@lucide/svelte/icons/refresh-cw";
	import Trash2 from "@lucide/svelte/icons/trash-2";

	// ── Types ────────────────────────────────────────────────────────────

	export interface AlertConfigProps {
		/** Optional server ID context */
		serverId?: string;
		/** Optional application ID context */
		applicationId?: string;
	}

	let {
		serverId,
		applicationId,
	}: AlertConfigProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let showForm = $state(false);
	let editingAlert = $state<AlertRule | null>(null);

	// ── Queries & Mutations ──────────────────────────────────────────────

	const rulesQuery = useAlertRules();
	const deleteMutation = useDeleteAlertRule();
	const pauseMutation = usePauseAlertRule();
	const resumeMutation = useResumeAlertRule();

	// ── Derived ──────────────────────────────────────────────────────────

	let filteredRules = $derived(() => {
		let rules = rulesQuery.data ?? [];
		if (serverId) {
			rules = rules.filter((r) => r.server_id === serverId);
		}
		if (applicationId) {
			rules = rules.filter((r) => r.application_id === applicationId);
		}
		return rules;
	});

	let activeCount = $derived(
		filteredRules().filter((r) => r.enabled && r.state === "active").length,
	);
	let firingCount = $derived(
		filteredRules().filter((r) => r.state === "firing").length,
	);

	// ── Handlers ─────────────────────────────────────────────────────────

	function handleCreateClick() {
		editingAlert = null;
		showForm = true;
	}

	function handleEditClick(rule: AlertRule) {
		editingAlert = rule;
		showForm = true;
	}

	function handleFormSave(_alert: AlertRule) {
		showForm = false;
		editingAlert = null;
		rulesQuery.refetch();
	}

	function handleFormCancel() {
		showForm = false;
		editingAlert = null;
	}

	async function handleDelete(id: string) {
		await deleteMutation.mutate({ id });
		rulesQuery.refetch();
	}

	async function handlePause(id: string) {
		await pauseMutation.mutate({ id });
		rulesQuery.refetch();
	}

	async function handleResume(id: string) {
		await resumeMutation.mutate({ id });
		rulesQuery.refetch();
	}

	// ── Helpers ──────────────────────────────────────────────────────────

	function formatMetric(metric: AlertMetric): string {
		const labels: Record<AlertMetric, string> = {
			cpu_percent: "CPU %",
			memory_percent: "Memory %",
			disk_percent: "Disk %",
			network_in_bytes: "Network In",
			network_out_bytes: "Network Out",
			container_cpu_percent: "Container CPU %",
			container_memory_percent: "Container Memory %",
			container_restart_count: "Restarts",
			uptime_secs: "Uptime",
			response_latency_ms: "Latency (ms)",
			error_rate_percent: "Error Rate %",
		};
		return labels[metric] ?? metric;
	}

	function formatAction(action: AlertAction): string {
		const labels: Record<AlertAction, string> = {
			notify: "Notify",
			webhook: "Webhook",
			restart_container: "Restart Container",
			scale_up: "Scale Up",
			scale_down: "Scale Down",
		};
		return labels[action] ?? action;
	}

	function severityVariant(severity: AlertSeverity): "default" | "secondary" | "destructive" | "outline" | "red" | "yellow" | "green" | "blue" | "orange" {
		switch (severity) {
			case "critical": return "red";
			case "warning": return "yellow";
			case "info": return "blue";
			default: return "default";
		}
	}

	function stateBadgeVariant(state: AlertRuleState): "default" | "secondary" | "destructive" | "outline" | "red" | "yellow" | "green" | "blue" | "orange" {
		switch (state) {
			case "active": return "green";
			case "paused": return "yellow";
			case "firing": return "red";
			default: return "default";
		}
	}

	function stateLabel(state: AlertRuleState): string {
		switch (state) {
			case "active": return "Active";
			case "paused": return "Paused";
			case "firing": return "Firing";
			default: return state;
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's monitoring card layout from
  show-free-container-monitoring.tsx exactly.
  Outer: rounded-xl bg-background flex flex-col gap-4
  Header: flex items-center justify-between, h1 text-2xl font-semibold tracking-tight
  Cards: same grid gap-6 lg:grid-cols-2 pattern for metric cards
-->
<div class="rounded-xl bg-background flex flex-col gap-4">
	<!-- Header -->
	<header class="flex items-center justify-between">
		<div class="space-y-1">
			<h1 class="text-2xl font-semibold tracking-tight">Alert Configuration</h1>
			<p class="text-sm text-muted-foreground">
				Configure monitoring alerts for your servers and applications
			</p>
		</div>
		<div class="flex items-center gap-2">
			<Button
				variant="outline"
				size="sm"
				onclick={() => rulesQuery.refetch()}
				disabled={rulesQuery.isLoading}
			>
				<RefreshCw class={cn("h-4 w-4 mr-1", rulesQuery.isLoading && "animate-spin")} />
				Refresh
			</Button>
			<Button
				size="sm"
				onclick={handleCreateClick}
				disabled={showForm}
			>
				<Plus class="h-4 w-4 mr-1" />
				Add Alert
			</Button>
		</div>
	</header>

	<!-- Summary Stats -->
	{#if !rulesQuery.isLoading && !rulesQuery.error}
		<div class="grid gap-4 grid-cols-1 sm:grid-cols-3">
			<div class="rounded-lg border text-card-foreground shadow-sm p-4">
				<div class="flex items-center gap-2">
					<Bell class="h-4 w-4 text-muted-foreground" />
					<h3 class="text-sm font-medium">Total Rules</h3>
				</div>
				<p class="mt-1 text-2xl font-bold">{filteredRules().length}</p>
			</div>
			<div class="rounded-lg border text-card-foreground shadow-sm p-4">
				<div class="flex items-center gap-2">
					<CheckCircle class="h-4 w-4 text-green-500" />
					<h3 class="text-sm font-medium">Active</h3>
				</div>
				<p class="mt-1 text-2xl font-bold">{activeCount}</p>
			</div>
			<div class="rounded-lg border text-card-foreground shadow-sm p-4">
				<div class="flex items-center gap-2">
					<AlertTriangle class="h-4 w-4 text-red-500" />
					<h3 class="text-sm font-medium">Firing</h3>
				</div>
				<p class="mt-1 text-2xl font-bold">{firingCount}</p>
			</div>
		</div>
	{/if}

	<!-- Loading -->
	{#if rulesQuery.isLoading}
		<div class="flex h-[300px] items-center justify-center">
			<Spinner size="lg" />
		</div>
	{/if}

	<!-- Error -->
	{#if rulesQuery.error}
		<div class="flex min-h-[200px] items-center justify-center p-4">
			<div class="text-center">
				<AlertTriangle class="h-8 w-8 mx-auto mb-2 text-destructive" />
				<p class="text-sm text-muted-foreground">Failed to load alert rules</p>
				<p class="text-xs text-destructive mt-1">{rulesQuery.error}</p>
			</div>
		</div>
	{/if}

	<!-- Alert Form (shown when creating or editing) -->
	{#if showForm}
		<AlertForm
			alert={editingAlert}
			{serverId}
			{applicationId}
			onsave={handleFormSave}
			oncancel={handleFormCancel}
		/>
	{/if}

	<!-- Alert Rules List -->
	{#if !rulesQuery.isLoading && !rulesQuery.error && !showForm}
		{#if filteredRules().length === 0}
			<!--
			  Visual parity: matches Dokploy's empty state pattern.
			  Card with centered content, same text styling.
			-->
			<Card class="bg-transparent">
				<CardContent class="flex min-h-[200px] flex-col items-center justify-center gap-3">
					<BellOff class="h-10 w-10 text-muted-foreground" />
					<div class="text-center">
						<p class="text-base font-medium">No alert rules configured</p>
						<p class="text-sm text-muted-foreground mt-1">
							Create an alert rule to monitor your infrastructure.
						</p>
					</div>
					<Button size="sm" onclick={handleCreateClick}>
						<Plus class="h-4 w-4 mr-1" />
						Create Your First Alert
					</Button>
				</CardContent>
			</Card>
		{:else}
			<div class="space-y-3">
				{#each filteredRules() as rule (rule.id)}
					<!--
					  Visual parity: matches Dokploy's metric card pattern from
					  show-free-container-monitoring.tsx — same Card bg-background,
					  same CardHeader flex-row layout with title and status badge.
					-->
					<Card class={cn(
						"bg-background transition-colors",
						rule.state === "firing" && "border-red-500/50",
						!rule.enabled && "opacity-60",
					)}>
						<CardHeader class="flex flex-row items-start justify-between space-y-0 pb-3">
							<div class="space-y-1">
								<div class="flex items-center gap-2">
									<CardTitle class="text-base font-medium">{rule.name}</CardTitle>
									<Badge variant={stateBadgeVariant(rule.state)}>
										{stateLabel(rule.state)}
									</Badge>
									<Badge variant={severityVariant(rule.severity)}>
										{rule.severity}
									</Badge>
									{#if !rule.enabled}
										<Badge variant="outline">Disabled</Badge>
									{/if}
								</div>
								{#if rule.description}
									<p class="text-sm text-muted-foreground">{rule.description}</p>
								{/if}
							</div>
							<div class="flex items-center gap-1">
								{#if rule.state === "paused"}
									<Button
										variant="ghost"
										size="icon"
										class="size-8"
										onclick={() => handleResume(rule.id)}
										disabled={resumeMutation.isPending}
										title="Resume alert"
									>
										<Play class="size-4" />
									</Button>
								{:else if rule.state === "active" || rule.state === "firing"}
									<Button
										variant="ghost"
										size="icon"
										class="size-8"
										onclick={() => handlePause(rule.id)}
										disabled={pauseMutation.isPending}
										title="Pause alert"
									>
										<Pause class="size-4" />
									</Button>
								{/if}
								<Button
									variant="ghost"
									size="icon"
									class="size-8"
									onclick={() => handleEditClick(rule)}
									title="Edit alert"
								>
									<Edit class="size-4" />
								</Button>
								<DeleteDialog
									confirmText={rule.name}
									ondelete={() => handleDelete(rule.id)}
									title="Delete Alert Rule"
									description="This will permanently remove this alert rule and stop all associated monitoring."
								>
									<Button
										variant="ghost"
										size="icon"
										class="size-8"
										title="Delete alert"
									>
										<Trash2 class="size-4 text-destructive" />
									</Button>
								</DeleteDialog>
							</div>
						</CardHeader>
						<CardContent class="pt-0">
							<div class="grid gap-3 grid-cols-2 sm:grid-cols-4">
								<div>
									<p class="text-xs text-muted-foreground font-medium">Metric</p>
									<p class="text-sm mt-0.5">{formatMetric(rule.metric)}</p>
								</div>
								<div>
									<p class="text-xs text-muted-foreground font-medium">Condition</p>
									<p class="text-sm mt-0.5 font-mono">
										{rule.operator === "gt" ? ">" : rule.operator === "gte" ? ">=" : rule.operator === "lt" ? "<" : rule.operator === "lte" ? "<=" : "="}
										{rule.threshold}
									</p>
								</div>
								<div>
									<p class="text-xs text-muted-foreground font-medium">Action</p>
									<p class="text-sm mt-0.5">{formatAction(rule.action)}</p>
								</div>
								<div>
									<p class="text-xs text-muted-foreground font-medium">Duration</p>
									<p class="text-sm mt-0.5">
										{rule.duration_seconds > 0 ? `${rule.duration_seconds}s` : "Immediate"}
									</p>
								</div>
							</div>
						</CardContent>
					</Card>
				{/each}
			</div>
		{/if}
	{/if}
</div>
