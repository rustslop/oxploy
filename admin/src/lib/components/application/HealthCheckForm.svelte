<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/advanced/cluster/swarm-forms/health-check-form.tsx

  Form for editing Docker Swarm health check configuration (Test commands,
  Interval, Timeout, StartPeriod, Retries).
  Visual parity: matches Dokploy's HealthCheckForm exactly — same form fields,
  same labels, same descriptions, same Input placeholders, same Button layout
  (Clear + Save Health Check), same dynamic Test Commands array with
  Add Command / Remove buttons, same Tailwind classes.

  Props:
    applicationId — the application to update
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import { Plus, Trash2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import Spinner from "$lib/components/shared/Spinner.svelte";
	import { useApplication, useUpdateApplication } from "$lib/api/queries/applications";
	import { applicationsApi } from "$lib/api/client";
	import type { HealthCheckSwarm } from "$lib/api/queries/applications";

	// ── Types ────────────────────────────────────────────────────────────

	export interface HealthCheckFormProps {
		/** Application ID to update */
		applicationId: string;
	}

	let { applicationId }: HealthCheckFormProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let testCommands = $state<string[]>([]);
	let interval = $state<string>("");
	let timeout = $state<string>("");
	let startPeriod = $state<string>("");
	let retries = $state<string>("");

	// ── Queries & Mutations ──────────────────────────────────────────────

	const { data, refetch } = useApplication(applicationId);
	const updateMutation = useUpdateApplication();

	// ── Effects ──────────────────────────────────────────────────────────

	// Sync form when application data loads
	$effect(() => {
		if (data?.health_check_swarm) {
			const hc = data.health_check_swarm;
			testCommands = hc.Test ? [...hc.Test] : [];
			interval = hc.Interval !== undefined ? String(hc.Interval) : "";
			timeout = hc.Timeout !== undefined ? String(hc.Timeout) : "";
			startPeriod = hc.StartPeriod !== undefined ? String(hc.StartPeriod) : "";
			retries = hc.Retries !== undefined ? String(hc.Retries) : "";
		}
	});

	// ── Handlers ─────────────────────────────────────────────────────────

	function addTestCommand() {
		testCommands = [...testCommands, ""];
	}

	function updateTestCommand(index: number, value: string) {
		const newCommands = [...testCommands];
		newCommands[index] = value;
		testCommands = newCommands;
	}

	function removeTestCommand(index: number) {
		testCommands = testCommands.filter((_: string, i: number) => i !== index);
	}

	function clearForm() {
		testCommands = [];
		interval = "";
		timeout = "";
		startPeriod = "";
		retries = "";
	}

	async function handleSubmit(e: SubmitEvent) {
		e.preventDefault();

		// Check if all values are empty — if so, send null to clear
		const hasAnyValue =
			testCommands.length > 0 ||
			interval !== "" ||
			timeout !== "" ||
			startPeriod !== "" ||
			retries !== "";

		const healthCheckSwarm: HealthCheckSwarm | null = hasAnyValue
			? {
					Test: testCommands,
					...(interval !== "" ? { Interval: Number(interval) } : {}),
					...(timeout !== "" ? { Timeout: Number(timeout) } : {}),
					...(startPeriod !== "" ? { StartPeriod: Number(startPeriod) } : {}),
					...(retries !== "" ? { Retries: Number(retries) } : {}),
				}
			: null;

		try {
			await applicationsApi.updateHealthCheck(applicationId, healthCheckSwarm);
			toast.success("Health check updated successfully");
			await refetch();
		} catch {
			toast.error("Error updating health check");
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's HealthCheckForm exactly.
  Same form layout with space-y-4, same field order (Test Commands, Interval,
  Timeout, StartPeriod, Retries), same placeholder text, same button layout
  with Clear (variant="outline") and Save Health Check in flex justify-end gap-2.
-->
<form onsubmit={handleSubmit} class="space-y-4">
	<!-- Test Commands -->
	<div>
		<Label>Test Commands</Label>
		<p class="text-sm text-muted-foreground">
			Command to run for health check (e.g., ["CMD-SHELL", "curl -f
			http://localhost:3000/health"])
		</p>
		<div class="space-y-2 mt-2">
			{#each testCommands as cmd, index}
				<div class="flex gap-2">
					<Input
						value={cmd}
						oninput={(e) => updateTestCommand(index, (e.target as HTMLInputElement).value)}
						placeholder={index === 0 ? "CMD-SHELL" : "curl -f http://localhost:3000/health"}
					/>
					<Button
						type="button"
						variant="destructive"
						size="sm"
						onclick={() => removeTestCommand(index)}
					>
						Remove
					</Button>
				</div>
			{/each}
			<Button
				type="button"
				variant="outline"
				size="sm"
				onclick={addTestCommand}
			>
				<Plus class="size-4 mr-1" />
				Add Command
			</Button>
		</div>
	</div>

	<!-- Interval -->
	<div class="space-y-2">
		<Label>Interval (nanoseconds)</Label>
		<p class="text-sm text-muted-foreground">
			Time between health checks (e.g., 10000000000 for 10 seconds)
		</p>
		<Input
			type="number"
			placeholder="10000000000"
			bind:value={interval}
		/>
	</div>

	<!-- Timeout -->
	<div class="space-y-2">
		<Label>Timeout (nanoseconds)</Label>
		<p class="text-sm text-muted-foreground">
			Maximum time to wait for health check response
		</p>
		<Input
			type="number"
			placeholder="10000000000"
			bind:value={timeout}
		/>
	</div>

	<!-- Start Period -->
	<div class="space-y-2">
		<Label>Start Period (nanoseconds)</Label>
		<p class="text-sm text-muted-foreground">
			Initial grace period before health checks begin
		</p>
		<Input
			type="number"
			placeholder="10000000000"
			bind:value={startPeriod}
		/>
	</div>

	<!-- Retries -->
	<div class="space-y-2">
		<Label>Retries</Label>
		<p class="text-sm text-muted-foreground">
			Number of consecutive failures needed to consider container unhealthy
		</p>
		<Input
			type="number"
			placeholder="3"
			bind:value={retries}
		/>
	</div>

	<!-- Action buttons -->
	<div class="flex justify-end gap-2">
		<Button
			type="button"
			variant="outline"
			onclick={clearForm}
		>
			Clear
		</Button>
		<Button
			type="submit"
			disabled={updateMutation.isPending}
		>
			{#if updateMutation.isPending}
				<Spinner size="sm" />
			{/if}
			Save Health Check
		</Button>
	</div>
</form>
