<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/ (alert history log)
  //! Pattern references:
  //!   - dokploy/apps/dokploy/components/dashboard/monitoring/free/container/show-free-container-monitoring.tsx (Card layout)
  //!   - Oxploy: admin/src/lib/components/DataTable.svelte (TanStack Table pattern)
  //!   - Oxploy: admin/src/lib/components/shared/StatusBadge.svelte (badge styling)
  //!   - Oxploy: admin/src/lib/components/application/DeploymentHistory.svelte (history list pattern)

  AlertHistory — alert history log table displaying fired and resolved alerts.
  Visual parity: matches Dokploy's monitoring card + table layout — same Card
  structure, same grid gap-4, same Table rows with Badge status indicators,
  same text-sm text-muted-foreground secondary text.

  Props:
    serverId — optional filter by server ID
    applicationId — optional filter by application ID
    refreshIntervalMs — optional auto-refresh interval in milliseconds
-->

<script lang="ts">
	import {
		useAlertHistory,
		type AlertEvent,
		type AlertSeverity,
		type AlertAction,
		type AlertOperator,
		type AlertMetric,
	} from "$lib/api/queries/monitoring";
	import {
		Table,
		TableBody,
		TableCell,
		TableHead,
		TableHeader,
		TableRow,
	} from "$lib/components/ui/table";
	import { Badge } from "$lib/components/ui/badge";
	import { Button } from "$lib/components/ui/button";
	import { Card, CardContent, CardHeader, CardTitle, CardDescription } from "$lib/components/ui/card";
	import { Spinner } from "$lib/components/shared";
	import { cn } from "$lib/utils.js";
	import AlertTriangle from "@lucide/svelte/icons/alert-triangle";
	import Bell from "@lucide/svelte/icons/bell";
	import CheckCircle from "@lucide/svelte/icons/check-circle";
	import Clock from "@lucide/svelte/icons/clock";
	import RefreshCw from "@lucide/svelte/icons/refresh-cw";
	import Search from "@lucide/svelte/icons/search";
	import { Input } from "$lib/components/ui/input";

	// ── Types ────────────────────────────────────────────────────────────

	export interface AlertHistoryProps {
		/** Optional filter by server ID */
		serverId?: string;
		/** Optional filter by application ID */
		applicationId?: string;
		/** Auto-refresh interval in milliseconds */
		refreshIntervalMs?: number;
	}

	let {
		serverId,
		applicationId,
		refreshIntervalMs,
	}: AlertHistoryProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let searchFilter = $state("");
	let severityFilter = $state<string>("all");
	let stateFilter = $state<string>("all");

	// ── Query ────────────────────────────────────────────────────────────

	const query = useAlertHistory(refreshIntervalMs);

	// ── Derived ──────────────────────────────────────────────────────────

	let filteredEvents = $derived(() => {
		let events = query.data ?? [];

		if (serverId) {
			events = events.filter((e) => e.server_id === serverId);
		}
		if (applicationId) {
			events = events.filter((e) => e.application_id === applicationId);
		}
		if (severityFilter !== "all") {
			events = events.filter((e) => e.severity === severityFilter);
		}
		if (stateFilter !== "all") {
			events = events.filter((e) => e.state === stateFilter);
		}
		if (searchFilter.trim()) {
			const search = searchFilter.toLowerCase();
			events = events.filter((e) =>
				e.rule_name.toLowerCase().includes(search) ||
				e.message.toLowerCase().includes(search) ||
				e.metric.toLowerCase().includes(search),
			);
		}

		return events;
	});

	// ── Helpers ──────────────────────────────────────────────────────────

	function formatTimestamp(iso: string): string {
		try {
			return new Date(iso).toLocaleString();
		} catch {
			return iso;
		}
	}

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

	function formatOperator(op: AlertOperator): string {
		const symbols: Record<AlertOperator, string> = {
			gt: ">",
			gte: ">=",
			lt: "<",
			lte: "<=",
			eq: "=",
		};
		return symbols[op] ?? op;
	}

	function formatAction(action: AlertAction): string {
		const labels: Record<AlertAction, string> = {
			notify: "Notify",
			webhook: "Webhook",
			restart_container: "Restart",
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
</script>

<!--
  Visual parity: matches Dokploy's monitoring card layout exactly.
  Outer: rounded-xl bg-background flex flex-col gap-4
  Card: bg-background with CardHeader and CardContent
  Table: same Table structure as DeploymentHistory
-->
<div class="rounded-xl bg-background flex flex-col gap-4">
	<header class="flex items-center justify-between">
		<div class="space-y-1">
			<h1 class="text-2xl font-semibold tracking-tight">Alert History</h1>
			<p class="text-sm text-muted-foreground">
				View fired and resolved alerts over time
			</p>
		</div>
		<Button
			variant="outline"
			size="sm"
			onclick={() => query.refetch()}
			disabled={query.isLoading}
		>
			<RefreshCw class={cn("h-4 w-4 mr-1", query.isLoading && "animate-spin")} />
			Refresh
		</Button>
	</header>

	<!-- Loading -->
	{#if query.isLoading}
		<Card class="bg-transparent">
			<CardContent class="flex h-[300px] items-center justify-center">
				<Spinner size="lg" />
			</CardContent>
		</Card>
	{/if}

	<!-- Error -->
	{#if query.error}
		<Card class="bg-transparent">
			<CardContent class="flex min-h-[200px] items-center justify-center">
				<div class="text-center">
					<AlertTriangle class="h-8 w-8 mx-auto mb-2 text-destructive" />
					<p class="text-sm text-muted-foreground">Failed to load alert history</p>
					<p class="text-xs text-destructive mt-1">{query.error}</p>
				</div>
			</CardContent>
		</Card>
	{/if}

	{#if !query.isLoading && !query.error}
		<!-- Filters -->
		<div class="flex items-center gap-4 flex-wrap">
			<div class="relative max-w-sm flex-1">
				<Search class="absolute left-3 top-1/2 -translate-y-1/2 size-4 text-muted-foreground" />
				<Input
					type="text"
					placeholder="Search alerts..."
					bind:value={searchFilter}
					class="pl-9"
				/>
			</div>
			<Select
				value={severityFilter}
				onValueChange={(v: string) => { severityFilter = v; }}
			>
				<SelectTrigger class="w-[150px]">
					<SelectValue placeholder="Severity" />
				</SelectTrigger>
				<SelectContent>
					<SelectItem value="all">All Severities</SelectItem>
					<SelectItem value="critical">Critical</SelectItem>
					<SelectItem value="warning">Warning</SelectItem>
					<SelectItem value="info">Info</SelectItem>
				</SelectContent>
			</Select>
			<Select
				value={stateFilter}
				onValueChange={(v: string) => { stateFilter = v; }}
			>
				<SelectTrigger class="w-[150px]">
					<SelectValue placeholder="State" />
				</SelectTrigger>
				<SelectContent>
					<SelectItem value="all">All States</SelectItem>
					<SelectItem value="firing">Firing</SelectItem>
					<SelectItem value="resolved">Resolved</SelectItem>
				</SelectContent>
			</Select>
		</div>

		<!-- Table -->
		<div class="rounded-xl border">
			<Table>
				<TableHeader>
					<TableRow class="bg-muted/30 hover:bg-muted/30">
						<TableHead class="w-[200px]">Rule</TableHead>
						<TableHead class="w-[100px]">Severity</TableHead>
						<TableHead class="w-[100px]">State</TableHead>
						<TableHead class="w-[160px]">Condition</TableHead>
						<TableHead class="w-[100px]">Action</TableHead>
						<TableHead>Message</TableHead>
						<TableHead class="w-[160px]">Fired At</TableHead>
						<TableHead class="w-[160px]">Resolved At</TableHead>
					</TableRow>
				</TableHeader>
				<TableBody>
					{#if filteredEvents().length === 0}
						<TableRow>
							<TableCell colspan={8} class="h-24 text-center text-muted-foreground">
								No alert events found.
							</TableCell>
						</TableRow>
					{:else}
						{#each filteredEvents() as event (event.id)}
							<TableRow class="hover:bg-muted/40 transition-colors">
								<!-- Rule Name -->
								<TableCell class="font-medium">
									{event.rule_name}
								</TableCell>

								<!-- Severity -->
								<TableCell>
									<Badge variant={severityVariant(event.severity)}>
										{event.severity}
									</Badge>
								</TableCell>

								<!-- State -->
								<TableCell>
									<div class="flex items-center gap-1.5">
										{#if event.state === "firing"}
											<AlertTriangle class="h-3.5 w-3.5 text-red-500" />
											<span class="text-sm font-medium text-red-500">Firing</span>
										{:else}
											<CheckCircle class="h-3.5 w-3.5 text-green-500" />
											<span class="text-sm font-medium text-green-500">Resolved</span>
										{/if}
									</div>
								</TableCell>

								<!-- Condition -->
								<TableCell>
									<span class="text-sm">
										{formatMetric(event.metric)} {formatOperator(event.operator)} {event.threshold}
									</span>
									<br />
									<span class="text-xs text-muted-foreground">
										Observed: {event.observed_value}
									</span>
								</TableCell>

								<!-- Action -->
								<TableCell>
									<span class="text-sm">{formatAction(event.action)}</span>
								</TableCell>

								<!-- Message -->
								<TableCell>
									<span class="text-sm text-muted-foreground line-clamp-2">
										{event.message}
									</span>
								</TableCell>

								<!-- Fired At -->
								<TableCell>
									<div class="flex items-center gap-1.5">
										<Clock class="h-3.5 w-3.5 text-muted-foreground" />
										<span class="text-sm text-muted-foreground">
											{formatTimestamp(event.fired_at)}
										</span>
									</div>
								</TableCell>

								<!-- Resolved At -->
								<TableCell>
									{#if event.resolved_at}
										<div class="flex items-center gap-1.5">
											<CheckCircle class="h-3.5 w-3.5 text-green-500" />
											<span class="text-sm text-muted-foreground">
												{formatTimestamp(event.resolved_at)}
											</span>
										</div>
									{:else}
										<span class="text-sm text-muted-foreground">--</span>
									{/if}
								</TableCell>
							</TableRow>
						{/each}
					{/if}
				</TableBody>
			</Table>
		</div>
	{/if}
</div>
