<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/ (alert configuration)
  //! Pattern references:
  //!   - dokploy/apps/dokploy/components/dashboard/monitoring/free/container/show-free-container-monitoring.tsx (Card layout)
  //!   - dokploy/apps/dokploy/components/dashboard/settings/cluster/registry/handle-registry.tsx (form in Dialog)
  //!   - Oxploy: admin/src/lib/components/application/EnvVarEditor.svelte (form patterns)
  //!   - Oxploy: admin/src/lib/components/shared/FormField.svelte (field wrapper)
  //!   - Oxploy: admin/src/lib/components/server/ServerMonitoring.svelte (native select pattern)

  AlertForm — add/edit alert configuration form with metric, threshold, action, and severity.
  Visual parity: matches Dokploy's form-in-card pattern with Card + CardContent layout,
  same space-y-4 spacing, same Label + Input/Select pattern, same Button styling for
  submit/cancel actions. Uses native <select> elements (same pattern as ServerMonitoring)
  to match the existing type-checked components.

  Props:
    alert — existing alert rule to edit (undefined for create mode)
    serverId — optional server ID context
    applicationId — optional application ID context
    onsave — callback after successful save
    oncancel — callback to dismiss the form
-->

<script lang="ts">
	import {
		type AlertRule,
		type AlertMetric,
		type AlertOperator,
		type AlertAction,
		type AlertSeverity,
		type CreateAlertRuleBody,
		type UpdateAlertRuleBody,
		useCreateAlertRule,
		useUpdateAlertRule,
	} from "$lib/api/queries/monitoring";
	import { apiFetch } from "$lib/api/client";
	import { Button } from "$lib/components/ui/button";
	import { Card, CardContent, CardHeader, CardTitle, CardDescription } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Textarea } from "$lib/components/ui/textarea";
	import { Switch } from "$lib/components/ui/switch";
	import { cn } from "$lib/utils.js";
	import AlertTriangle from "@lucide/svelte/icons/alert-triangle";
	import Bell from "@lucide/svelte/icons/bell";
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import Save from "@lucide/svelte/icons/save";
	import X from "@lucide/svelte/icons/x";

	// ── Types ────────────────────────────────────────────────────────────

	export interface AlertFormProps {
		/** Existing alert rule to edit (undefined = create mode) */
		alert?: AlertRule | null;
		/** Optional server ID context */
		serverId?: string;
		/** Optional application ID context */
		applicationId?: string;
		/** Callback after successful save */
		onsave: () => void;
		/** Callback to dismiss the form */
		oncancel: () => void;
	}

	let {
		alert,
		serverId,
		applicationId,
		onsave,
		oncancel,
	}: AlertFormProps = $props();

	// ── Constants ────────────────────────────────────────────────────────

	const METRIC_OPTIONS: { value: AlertMetric; label: string }[] = [
		{ value: "cpu_percent", label: "CPU Usage (%)" },
		{ value: "memory_percent", label: "Memory Usage (%)" },
		{ value: "disk_percent", label: "Disk Usage (%)" },
		{ value: "network_in_bytes", label: "Network In (bytes)" },
		{ value: "network_out_bytes", label: "Network Out (bytes)" },
		{ value: "uptime_secs", label: "Uptime (seconds)" },
		{ value: "container_cpu_percent", label: "Container CPU (%)" },
		{ value: "container_memory_percent", label: "Container Memory (%)" },
		{ value: "container_restart_count", label: "Container Restart Count" },
		{ value: "response_latency_ms", label: "Response Latency (ms)" },
		{ value: "error_rate_percent", label: "Error Rate (%)" },
	];

	const OPERATOR_OPTIONS: { value: AlertOperator; label: string }[] = [
		{ value: "gt", label: "Greater than (>)" },
		{ value: "gte", label: "Greater than or equal (>=)" },
		{ value: "lt", label: "Less than (<)" },
		{ value: "lte", label: "Less than or equal (<=)" },
		{ value: "eq", label: "Equal to (=)" },
	];

	const ACTION_OPTIONS: { value: AlertAction; label: string }[] = [
		{ value: "notify", label: "Send Notification" },
		{ value: "webhook", label: "Call Webhook" },
		{ value: "restart_container", label: "Restart Container" },
		{ value: "scale_up", label: "Scale Up" },
		{ value: "scale_down", label: "Scale Down" },
	];

	const SEVERITY_OPTIONS: { value: AlertSeverity; label: string }[] = [
		{ value: "info", label: "Info" },
		{ value: "warning", label: "Warning" },
		{ value: "critical", label: "Critical" },
	];

	// ── Helpers ──────────────────────────────────────────────────────────

	// Evaluate alert prop lazily to avoid capturing initial value
	function getAlertProp(): AlertRule | null | undefined {
		return alert;
	}

	const isEditing = $derived(!!getAlertProp());

	// ── Form state ──────────────────────────────────────────────────────

	let name = $state(getAlertProp()?.name ?? "");
	let description = $state(getAlertProp()?.description ?? "");
	let metric = $state<string>(getAlertProp()?.metric ?? "cpu_percent");
	let operator = $state<string>(getAlertProp()?.operator ?? "gt");
	let threshold = $state(String(getAlertProp()?.threshold ?? 80));
	let durationSeconds = $state(String(getAlertProp()?.duration_seconds ?? 300));
	let action = $state<string>(getAlertProp()?.action ?? "notify");
	let severity = $state<string>(getAlertProp()?.severity ?? "warning");
	let webhookUrl = $state(getAlertProp()?.webhook_url ?? "");
	let enabled = $state(getAlertProp()?.enabled ?? true);

	// ── Derived ─────────────────────────────────────────────────────────

	let thresholdError = $derived<string | null>(
		threshold === "" ? "Threshold is required" :
		isNaN(Number(threshold)) ? "Must be a number" :
		Number(threshold) < 0 ? "Must be non-negative" :
		null,
	);

	let durationError = $derived<string | null>(
		durationSeconds === "" ? null :
		isNaN(Number(durationSeconds)) ? "Must be a number" :
		Number(durationSeconds) < 0 ? "Must be non-negative" :
		null,
	);

	let nameError = $derived<string | null>(
		name.trim() === "" ? "Name is required" : null,
	);

	let webhookError = $derived<string | null>(
		action === "webhook" && webhookUrl.trim() === "" ? "Webhook URL is required for webhook action" : null,
	);

	let hasErrors = $derived(
		nameError !== null || thresholdError !== null || durationError !== null || webhookError !== null,
	);

	// ── Mutation state ───────────────────────────────────────────────────

	let isPending = $state(false);
	let mutationError = $state<string | null>(null);

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleSubmit(e: SubmitEvent) {
		e.preventDefault();
		if (hasErrors) return;

		const thresholdNum = Number(threshold);
		const durationNum = Number(durationSeconds) || 0;

		isPending = true;
		mutationError = null;

		try {
			if (isEditing && getAlertProp()) {
				const alertId = getAlertProp()!.id;
				const body: UpdateAlertRuleBody = {
					name: name.trim(),
					description: description.trim() || undefined,
					metric: metric as AlertMetric,
					operator: operator as AlertOperator,
					threshold: thresholdNum,
					duration_seconds: durationNum,
					action: action as AlertAction,
					severity: severity as AlertSeverity,
					webhook_url: action === "webhook" ? webhookUrl.trim() : null,
					enabled,
				};
				await apiFetch<AlertRule>(`/monitoring/alerts/${alertId}`, {
					method: "PATCH",
					body: JSON.stringify(body),
				});
			} else {
				const body: CreateAlertRuleBody = {
					name: name.trim(),
					description: description.trim() || undefined,
					metric: metric as AlertMetric,
					operator: operator as AlertOperator,
					threshold: thresholdNum,
					duration_seconds: durationNum,
					action: action as AlertAction,
					severity: severity as AlertSeverity,
					server_id: serverId,
					application_id: applicationId,
					webhook_url: action === "webhook" ? webhookUrl.trim() : undefined,
					enabled,
				};
				await apiFetch<AlertRule>("/monitoring/alerts", {
					method: "POST",
					body: JSON.stringify(body),
				});
			}
			onsave();
		} catch (err) {
			mutationError = err instanceof Error ? err.message : String(err);
		} finally {
			isPending = false;
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's form-in-card pattern from handle-registry.tsx exactly.
  Card with bg-transparent, CardHeader with title/description,
  CardContent with space-y-4, same Label + Input/Select pattern.
  Uses native <select> elements matching ServerMonitoring.svelte pattern.
-->
<Card class="bg-transparent">
	<CardHeader>
		<CardTitle class="flex items-center gap-2 text-xl">
			<Bell class="h-5 w-5" />
			{isEditing ? "Edit Alert Rule" : "Create Alert Rule"}
		</CardTitle>
		<CardDescription>
			{isEditing ? "Modify the alert configuration below." : "Configure a new monitoring alert rule."}
		</CardDescription>
	</CardHeader>
	<CardContent>
		<form onsubmit={handleSubmit} class="space-y-4">
			<!-- Name -->
			<div class="space-y-2">
				<Label for="alert-name" class="text-sm font-medium">
					Name <span class="text-destructive">*</span>
				</Label>
				<Input
					id="alert-name"
					bind:value={name}
					placeholder="High CPU usage alert"
					aria-invalid={nameError ? true : undefined}
					class={cn(nameError && "border-destructive focus-visible:ring-destructive/30")}
				/>
				{#if nameError}
					<p class="text-sm font-medium text-destructive">{nameError}</p>
				{/if}
			</div>

			<!-- Description -->
			<div class="space-y-2">
				<Label for="alert-description" class="text-sm font-medium">Description</Label>
				<Textarea
					id="alert-description"
					bind:value={description}
					placeholder="Describe what this alert monitors..."
					rows={2}
				/>
			</div>

			<!-- Metric + Operator row -->
			<div class="grid gap-4 md:grid-cols-2">
				<div class="space-y-2">
					<Label for="alert-metric" class="text-sm font-medium">
						Metric <span class="text-destructive">*</span>
					</Label>
					<select
						id="alert-metric"
						bind:value={metric}
						class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-sm transition-colors placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50"
					>
						{#each METRIC_OPTIONS as opt (opt.value)}
							<option value={opt.value}>{opt.label}</option>
						{/each}
					</select>
				</div>

				<div class="space-y-2">
					<Label for="alert-operator" class="text-sm font-medium">
						Condition <span class="text-destructive">*</span>
					</Label>
					<select
						id="alert-operator"
						bind:value={operator}
						class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-sm transition-colors placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50"
					>
						{#each OPERATOR_OPTIONS as opt (opt.value)}
							<option value={opt.value}>{opt.label}</option>
						{/each}
					</select>
				</div>
			</div>

			<!-- Threshold + Duration row -->
			<div class="grid gap-4 md:grid-cols-2">
				<div class="space-y-2">
					<Label for="alert-threshold" class="text-sm font-medium">
						Threshold <span class="text-destructive">*</span>
					</Label>
					<Input
						id="alert-threshold"
						type="number"
						bind:value={threshold}
						placeholder="80"
						min="0"
						aria-invalid={thresholdError ? true : undefined}
						class={cn(thresholdError && "border-destructive focus-visible:ring-destructive/30")}
					/>
					{#if thresholdError}
						<p class="text-sm font-medium text-destructive">{thresholdError}</p>
					{/if}
				</div>

				<div class="space-y-2">
					<Label for="alert-duration" class="text-sm font-medium">
						Duration (seconds)
					</Label>
					<Input
						id="alert-duration"
						type="number"
						bind:value={durationSeconds}
						placeholder="300"
						min="0"
						aria-invalid={durationError ? true : undefined}
						class={cn(durationError && "border-destructive focus-visible:ring-destructive/30")}
					/>
					{#if durationError}
						<p class="text-sm font-medium text-destructive">{durationError}</p>
					{/if}
					<p class="text-sm text-muted-foreground">How long the condition must persist before firing.</p>
				</div>
			</div>

			<!-- Action + Severity row -->
			<div class="grid gap-4 md:grid-cols-2">
				<div class="space-y-2">
					<Label for="alert-action" class="text-sm font-medium">
						Action <span class="text-destructive">*</span>
					</Label>
					<select
						id="alert-action"
						bind:value={action}
						class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-sm transition-colors placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50"
					>
						{#each ACTION_OPTIONS as opt (opt.value)}
							<option value={opt.value}>{opt.label}</option>
						{/each}
					</select>
				</div>

				<div class="space-y-2">
					<Label for="alert-severity" class="text-sm font-medium">Severity</Label>
					<select
						id="alert-severity"
						bind:value={severity}
						class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-sm transition-colors placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50"
					>
						{#each SEVERITY_OPTIONS as opt (opt.value)}
							<option value={opt.value}>{opt.label}</option>
						{/each}
					</select>
				</div>
			</div>

			<!-- Webhook URL (shown only for webhook action) -->
			{#if action === "webhook"}
				<div class="space-y-2">
					<Label for="alert-webhook" class="text-sm font-medium">
						Webhook URL <span class="text-destructive">*</span>
					</Label>
					<Input
						id="alert-webhook"
						type="url"
						bind:value={webhookUrl}
						placeholder="https://hooks.example.com/..."
						aria-invalid={webhookError ? true : undefined}
						class={cn(webhookError && "border-destructive focus-visible:ring-destructive/30")}
					/>
					{#if webhookError}
						<p class="text-sm font-medium text-destructive">{webhookError}</p>
					{/if}
				</div>
			{/if}

			<!-- Enabled switch -->
			<div class="flex items-center gap-3">
				<Switch bind:checked={enabled} id="alert-enabled" />
				<Label for="alert-enabled" class="text-sm font-medium cursor-pointer">
					Enabled
				</Label>
			</div>

			<!-- Mutation error -->
			{#if mutationError}
				<div class="flex items-center gap-2 rounded-lg bg-destructive/10 p-3 text-sm text-destructive">
					<AlertTriangle class="h-4 w-4 shrink-0" />
					{mutationError}
				</div>
			{/if}

			<!-- Actions -->
			<div class="flex items-center justify-end gap-2 pt-2">
				<Button
					type="button"
					variant="outline"
					onclick={oncancel}
					disabled={isPending}
				>
					<X class="h-4 w-4 mr-1" />
					Cancel
				</Button>
				<Button
					type="submit"
					disabled={isPending || hasErrors}
				>
					{#if isPending}
						<Loader2 class="h-4 w-4 mr-1 animate-spin" />
					{:else}
						<Save class="h-4 w-4 mr-1" />
					{/if}
					{isEditing ? "Update Alert" : "Create Alert"}
				</Button>
			</div>
		</form>
	</CardContent>
</Card>
