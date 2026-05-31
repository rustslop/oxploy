<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/advanced/show-resources.tsx

  Full resource limits configuration card for an application or database service.
  Visual parity: matches Dokploy's ShowResources exactly — same Card layout with
  "Resources" title and description, same AlertBlock info message, same grid form
  for memory and CPU limits/reservations, same ulimits section with Add button,
  same ulimit rows with Select + Soft/Hard inputs + delete button, same Save button.

  Props:
    id   — the service ID
    type — the service type (application, postgres, mysql, etc.)
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import Plus from "@lucide/svelte/icons/plus";
	import Trash2 from "@lucide/svelte/icons/trash-2";
	import Info from "@lucide/svelte/icons/info";
	import { Button } from "$lib/components/ui/button";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import {
		Select,
		SelectContent,
		SelectItem,
		SelectTrigger,
		SelectValue,
	} from "$lib/components/ui/select";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import {
		Tooltip,
		TooltipContent,
		TooltipProvider,
		TooltipTrigger,
	} from "$lib/components/ui/tooltip";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import Spinner from "$lib/components/shared/Spinner.svelte";
	import ResourceForm from "$lib/components/application/ResourceForm.svelte";
	import { useApplication, useUpdateApplication } from "$lib/api/queries/applications";
	import { applicationsApi } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export type ServiceType =
		| "application"
		| "libsql"
		| "mariadb"
		| "mongo"
		| "mysql"
		| "postgres"
		| "redis";

	export interface ResourceLimitsProps {
		/** Service ID */
		id: string;
		/** Service type */
		type: ServiceType;
	}

	interface UlimitEntry {
		id: string;
		Name: string;
		Soft: number;
		Hard: number;
	}

	// ── Ulimit presets (matches Dokploy exactly) ─────────────────────────

	const ULIMIT_PRESETS = [
		{ value: "nofile", label: "nofile (Open Files)" },
		{ value: "nproc", label: "nproc (Processes)" },
		{ value: "memlock", label: "memlock (Locked Memory)" },
		{ value: "stack", label: "stack (Stack Size)" },
		{ value: "core", label: "core (Core File Size)" },
		{ value: "cpu", label: "cpu (CPU Time)" },
		{ value: "data", label: "data (Data Segment)" },
		{ value: "fsize", label: "fsize (File Size)" },
		{ value: "locks", label: "locks (File Locks)" },
		{ value: "msgqueue", label: "msgqueue (Message Queues)" },
		{ value: "nice", label: "nice (Nice Priority)" },
		{ value: "rtprio", label: "rtprio (Real-time Priority)" },
		{ value: "sigpending", label: "sigpending (Pending Signals)" },
	];

	// ── Props ────────────────────────────────────────────────────────────

	let { id, type }: ResourceLimitsProps = $props();

	// ── Queries & Mutations ──────────────────────────────────────────────

	const { data, refetch } = useApplication(id);
	const updateMutation = useUpdateApplication();

	// ── State ────────────────────────────────────────────────────────────

	let cpuLimit = $state("");
	let cpuReservation = $state("");
	let memoryLimit = $state("");
	let memoryReservation = $state("");
	let ulimits: UlimitEntry[] = $state([]);

	// ── Effects ──────────────────────────────────────────────────────────

	// Populate form from fetched data
	$effect(() => {
		if (data) {
			const raw = data as unknown as Record<string, unknown>;
			cpuLimit = String(raw.cpu_limit ?? "") || "";
			cpuReservation = String(raw.cpu_reservation ?? "") || "";
			memoryLimit = String(raw.memory_limit ?? "") || "";
			memoryReservation = String(raw.memory_reservation ?? "") || "";
			const rawUlimits = raw.ulimits_swarm;
			if (Array.isArray(rawUlimits) && rawUlimits.length > 0) {
				ulimits = rawUlimits.map((u: Record<string, unknown>, i: number) => ({
					id: `ulimit-${i}-${Date.now()}`,
					Name: String(u.Name ?? "nofile"),
					Soft: typeof u.Soft === "number" ? u.Soft : 65535,
					Hard: typeof u.Hard === "number" ? u.Hard : 65535,
				}));
			} else {
				ulimits = [];
			}
		}
	});

	// ── Handlers ─────────────────────────────────────────────────────────

	function addUlimit() {
		ulimits = [
			...ulimits,
			{
				id: `ulimit-${ulimits.length}-${Date.now()}`,
				Name: "nofile",
				Soft: 65535,
				Hard: 65535,
			},
		];
	}

	function removeUlimit(index: number) {
		ulimits = ulimits.filter((_, i) => i !== index);
	}

	function updateUlimitName(index: number, name: string) {
		ulimits = ulimits.map((u, i) =>
			i === index ? { ...u, Name: name } : u,
		);
	}

	function updateUlimitSoft(index: number, value: string) {
		const num = Number(value);
		ulimits = ulimits.map((u, i) =>
			i === index ? { ...u, Soft: Number.isNaN(num) ? -1 : num } : u,
		);
	}

	function updateUlimitHard(index: number, value: string) {
		const num = Number(value);
		ulimits = ulimits.map((u, i) =>
			i === index ? { ...u, Hard: Number.isNaN(num) ? -1 : num } : u,
		);
	}

	async function handleSubmit(e: SubmitEvent) {
		e.preventDefault();

		try {
			await applicationsApi.update(id, {
				cpu_limit: cpuLimit ? Number(cpuLimit) : null,
				memory_limit: memoryLimit ? Number(memoryLimit) : null,
				...(cpuReservation ? { cpu_reservation: cpuReservation } : {}),
				...(memoryReservation ? { memory_reservation: memoryReservation } : {}),
				...(ulimits.length > 0
					? {
							ulimits_swarm: ulimits.map((u) => ({
								Name: u.Name,
								Soft: u.Soft,
								Hard: u.Hard,
							})),
						}
					: { ulimits_swarm: null }),
			} as Record<string, unknown>);
			toast.success("Resources Updated");
			await refetch();
		} catch {
			toast.error("Error updating the resources");
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's ShowResources exactly.
  Card with "Resources" title and description.
  CardContent: flex flex-col gap-4.
  AlertBlock info about redeploying.
  Form with grid w-full gap-8.
  md:grid-cols-2 for resource fields.
  Ulimits section with space-y-4.
  Ulimit rows: flex items-start gap-3 p-3 border rounded-lg bg-muted/30.
  Save button: flex w-full justify-end.
-->
<Card class="bg-background">
	<CardHeader>
		<CardTitle class="text-xl">Resources</CardTitle>
		<CardDescription>
			If you want to decrease or increase the resources to a specific.
			application or database
		</CardDescription>
	</CardHeader>
	<CardContent class="flex flex-col gap-4">
		<AlertBlock type="info">
			Please remember to click Redeploy after modify the resources to apply
			the changes.
		</AlertBlock>

		<form
			id="resource-form"
			onsubmit={handleSubmit}
			class="grid w-full gap-8"
		>
			<!-- CPU / Memory fields -->
			<ResourceForm
				{cpuLimit}
				{cpuReservation}
				{memoryLimit}
				{memoryReservation}
				onCpuLimitChange={(v: string) => (cpuLimit = v)}
				onCpuReservationChange={(v: string) => (cpuReservation = v)}
				onMemoryLimitChange={(v: string) => (memoryLimit = v)}
				onMemoryReservationChange={(v: string) => (memoryReservation = v)}
			/>

			<!-- Ulimits Section -->
			<div class="space-y-4">
				<div class="flex items-center justify-between">
					<div class="flex items-center gap-2">
						<Label class="text-base">Ulimits</Label>
						<TooltipProvider delayDuration={0}>
							<Tooltip>
								<TooltipTrigger>
									<Info class="h-4 w-4 text-muted-foreground" />
								</TooltipTrigger>
								<TooltipContent class="max-w-xs">
									<p>
										Set resource limits for the container. Each ulimit has
										a soft limit (warning threshold) and hard limit
										(maximum allowed). Use -1 for unlimited.
									</p>
								</TooltipContent>
							</Tooltip>
						</TooltipProvider>
					</div>
					<Button
						type="button"
						variant="outline"
						size="sm"
						onclick={addUlimit}
					>
						<Plus class="h-4 w-4 mr-1" />
						Add Ulimit
					</Button>
				</div>

				{#if ulimits.length > 0}
					<div class="space-y-3">
						{#each ulimits as ulimit, index (ulimit.id)}
							<div class="flex items-start gap-3 p-3 border rounded-lg bg-muted/30">
								<!-- Ulimit Type select -->
								<div class="flex-1 space-y-1">
									<Label class="text-xs">Type</Label>
									<Select
										type="single"
										value={ulimit.Name}
										onValueChange={(val: string | string[]) => updateUlimitName(index, Array.isArray(val) ? val[0] ?? "" : val)}
									>
										<SelectTrigger>
											<SelectValue placeholder="Select ulimit" />
										</SelectTrigger>
										<SelectContent>
											{#each ULIMIT_PRESETS as preset}
												<SelectItem value={preset.value}>
													{preset.label}
												</SelectItem>
											{/each}
										</SelectContent>
									</Select>
								</div>

								<!-- Soft Limit -->
								<div class="w-32 space-y-1">
									<Label class="text-xs">Soft Limit</Label>
									<Input
										type="number"
										min={-1}
										placeholder="65535"
										value={typeof ulimit.Soft === "number" ? ulimit.Soft : ""}
										oninput={(e: Event) => {
											const target = e.target as HTMLInputElement;
											updateUlimitSoft(index, target.value);
										}}
									/>
								</div>

								<!-- Hard Limit -->
								<div class="w-32 space-y-1">
									<Label class="text-xs">Hard Limit</Label>
									<Input
										type="number"
										min={-1}
										placeholder="65535"
										value={typeof ulimit.Hard === "number" ? ulimit.Hard : ""}
										oninput={(e: Event) => {
											const target = e.target as HTMLInputElement;
											updateUlimitHard(index, target.value);
										}}
									/>
								</div>

								<!-- Delete -->
								<Button
									type="button"
									variant="ghost"
									size="icon"
									class="mt-6 text-destructive hover:text-destructive"
									onclick={() => removeUlimit(index)}
								>
									<Trash2 class="h-4 w-4" />
								</Button>
							</div>
						{/each}
					</div>
				{/if}

				{#if ulimits.length === 0}
					<p class="text-sm text-muted-foreground">
						No ulimits configured. Click &quot;Add Ulimit&quot; to set
						resource limits.
					</p>
				{/if}
			</div>

			<!-- Save -->
			<div class="flex w-full justify-end">
				<Button type="submit" disabled={updateMutation.isPending}>
					{#if updateMutation.isPending}
						<Spinner size="sm" />
					{/if}
					Save
				</Button>
			</div>
		</form>
	</CardContent>
</Card>
