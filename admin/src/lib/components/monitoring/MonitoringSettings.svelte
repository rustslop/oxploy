<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/setup-monitoring.tsx

  MonitoringSettings provides a full monitoring configuration form for:
  - Server refresh rate, port, retention days, cron cleanup schedule
  - Container refresh rate and service include/exclude filters
  - CPU and memory alert thresholds (via ThresholdForm sub-component)
  - Metrics token (show/hide + generate) and callback URL

  Visual parity: matches Dokploy's SetupMonitoring exactly — same CardHeader with
  LayoutDashboardIcon, same CardContent with space-y-6 py-6 border-t, same form
  field layout, same AlertBlock info warning, same Button "Save changes" in
  flex items-center justify-end gap-2, same service badge Popover picker pattern.

  Props:
    serverId — optional server ID; when provided, loads server-specific config;
               when omitted, loads web server (global) config
-->

<script lang="ts">
	import { toast } from "svelte-sonner";
	import { cn } from "$lib/utils";
	import LayoutDashboard from "@lucide/svelte/icons/layout-dashboard";
	import Eye from "@lucide/svelte/icons/eye";
	import EyeOff from "@lucide/svelte/icons/eye-off";
	import RefreshCw from "@lucide/svelte/icons/refresh-cw";
	import X from "@lucide/svelte/icons/x";
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Badge } from "$lib/components/ui/badge";
	import {
		Popover,
		PopoverContent,
		PopoverTrigger,
	} from "$lib/components/ui/popover";
	import {
		Root as Command,
		CommandEmpty,
		CommandGroup,
		CommandInput,
		CommandItem,
	} from "$lib/components/ui/command";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import ThresholdForm from "./ThresholdForm.svelte";
	import {
		useWebServerMonitoringConfig,
		useServerMonitoringConfig,
		useUpdateMonitoringConfig,
		type MonitoringConfig,
	} from "$lib/api/queries/monitoring";

	// ── Types ────────────────────────────────────────────────────────────

	export interface MonitoringSettingsProps {
		/** Optional server ID for server-specific config. If omitted, uses web server (global) config */
		serverId?: string;
		/** Optional additional CSS class */
		class?: string;
	}

	let { serverId, class: className }: MonitoringSettingsProps = $props();

	// ── Sample services for the popover ──────────────────────────────────
	// In production, this would come from an API query for project services.
	// Matches Dokploy's extractServicesFromProjects pattern.

	const sampleServices: string[] = [];

	// ── Queries ──────────────────────────────────────────────────────────

	const webServerQuery = useWebServerMonitoringConfig();
	const serverQuery = serverId ? useServerMonitoringConfig(serverId) : null;
	const updateMutation = useUpdateMonitoringConfig();

	// ── Active data source ───────────────────────────────────────────────

	let configData = $derived(
		serverId
			? serverQuery?.data ?? null
			: webServerQuery.data ?? null,
	);

	// ── Form state ───────────────────────────────────────────────────────

	let serverRefreshRate = $state(20);
	let containerRefreshRate = $state(20);
	let serverPort = $state(4500);
	let retentionDays = $state(7);
	let cronJob = $state("0 0 * * *");
	let token = $state("");
	let urlCallback = $state("");
	let cpuThreshold = $state(0);
	let memoryThreshold = $state(0);
	let includeServices = $state<string[]>([]);
	let excludeServices = $state<string[]>([]);

	let showToken = $state(false);
	let includeSearch = $state("");
	let excludeSearch = $state("");

	// ── Sync form from loaded data ───────────────────────────────────────

	$effect(() => {
		if (configData?.metricsConfig) {
			const mc = configData.metricsConfig;
			serverRefreshRate = mc.server.refreshRate ?? 20;
			containerRefreshRate = mc.containers.refreshRate ?? 20;
			serverPort = mc.server.port ?? 4500;
			retentionDays = mc.server.retentionDays ?? 7;
			cronJob = mc.server.cronJob || "0 0 * * *";
			token = mc.server.token || generateToken();
			urlCallback = mc.server.urlCallback || "";
			cpuThreshold = mc.server.thresholds?.cpu ?? 0;
			memoryThreshold = mc.server.thresholds?.memory ?? 0;
			includeServices = mc.containers.services?.include ?? [];
			excludeServices = mc.containers.services?.exclude ?? [];
		}
	});

	// ── Token generation ─────────────────────────────────────────────────

	function generateToken(): string {
		const array = new Uint8Array(64);
		crypto.getRandomValues(array);
		return Array.from(array, (byte) => byte.toString(16).padStart(2, "0")).join("");
	}

	// ── Number input helper ──────────────────────────────────────────────

	function handleNumberInput(e: Event, setter: (v: number) => void) {
		const input = e.target as HTMLInputElement;
		const val = input.value;
		if (val === "") {
			setter(0);
		} else {
			const num = parseInt(val, 10);
			if (!isNaN(num)) setter(num);
		}
	}

	// ── Service filter helpers ───────────────────────────────────────────

	// Available services for the include popover (not already included or excluded)
	let availableIncludeServices = $derived(
		sampleServices.filter(
			(s) =>
				!includeServices.includes(s) &&
				!excludeServices.includes(s) &&
				s.toLowerCase().includes(includeSearch.toLowerCase()),
		),
	);

	// Available services for the exclude popover (not already excluded or included)
	let availableExcludeServices = $derived([
		...sampleServices.filter(
			(s) =>
				!excludeServices.includes(s) &&
				!includeServices.includes(s) &&
				s.toLowerCase().includes(excludeSearch.toLowerCase()),
		),
		...(!excludeServices.includes("*") ? ["*"] : []),
	]);

	function addIncludeService(service: string) {
		includeServices = [...includeServices, service];
		includeSearch = "";
	}

	function removeIncludeService(service: string) {
		includeServices = includeServices.filter((s) => s !== service);
	}

	function addExcludeService(service: string) {
		excludeServices = [...excludeServices, service];
		excludeSearch = "";
	}

	function removeExcludeService(service: string) {
		excludeServices = excludeServices.filter((s) => s !== service);
	}

	// ── Submit handler ───────────────────────────────────────────────────

	async function handleSubmit(e: SubmitEvent) {
		e.preventDefault();

		const metricsConfig: MonitoringConfig = {
			server: {
				refreshRate: serverRefreshRate,
				port: serverPort,
				token,
				urlCallback,
				retentionDays,
				thresholds: {
					cpu: cpuThreshold,
					memory: memoryThreshold,
				},
				cronJob,
			},
			containers: {
				refreshRate: containerRefreshRate,
				services: {
					include: includeServices,
					exclude: excludeServices,
				},
			},
		};

		try {
			await updateMutation.mutate({
				serverId: serverId || undefined,
				metricsConfig,
			});
			toast.success("Monitoring settings saved successfully");
		} catch {
			toast.error("Error updating monitoring settings");
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's SetupMonitoring exactly.
  CardHeader with LayoutDashboardIcon "Monitoring" title.
  CardContent with space-y-6 py-6 border-t.
  Form with flex w-full flex-col gap-4.
  AlertBlock info about refresh rate at the top.
  Each field: FormLabel + Input + description, same layout.
  Save button in flex items-center justify-end gap-2.
-->
<div class={cn("w-full", className)}>
	<CardHeader class="">
		<CardTitle class="text-xl flex flex-row gap-2">
			<LayoutDashboard class="size-6 text-muted-foreground self-center" />
			Monitoring
		</CardTitle>
		<CardDescription>
			Monitor your servers and containers in realtime with notifications
			when they reach their thresholds.
		</CardDescription>
	</CardHeader>
	<CardContent class="space-y-6 py-6 border-t">
		<form
			onsubmit={handleSubmit}
			class="flex w-full flex-col gap-4"
		>
			<!--
			  Visual parity: matches Dokploy's AlertBlock info exactly.
			  Same blue info styling, same message about refresh rate.
			-->
			<AlertBlock type="info">
				Using a lower refresh rate will make your CPU and memory usage
				higher, we recommend 30-60 seconds
			</AlertBlock>

			<div class="flex flex-col gap-4">
				<!-- Server Refresh Rate -->
				<!--
				  Visual parity: matches Dokploy's "Server Refresh Rate" field exactly.
				  Same FormLabel, NumberInput, FormDescription layout.
				-->
				<div class="flex flex-col justify-center max-sm:items-center space-y-2">
					<Label>Server Refresh Rate</Label>
					<Input
						type="number"
						placeholder="10"
						min="2"
						value={serverRefreshRate}
						oninput={(e) => handleNumberInput(e, (v) => (serverRefreshRate = v))}
					/>
					<p class="text-sm text-muted-foreground">
						Please set the refresh rate for the server in seconds
					</p>
				</div>

				<!-- Container Refresh Rate -->
				<!--
				  Visual parity: matches Dokploy's "Container Refresh Rate" field exactly.
				-->
				<div class="flex flex-col justify-center max-sm:items-center space-y-2">
					<Label>Container Refresh Rate</Label>
					<Input
						type="number"
						placeholder="10"
						min="2"
						value={containerRefreshRate}
						oninput={(e) => handleNumberInput(e, (v) => (containerRefreshRate = v))}
					/>
					<p class="text-sm text-muted-foreground">
						Please set the refresh rate for the containers in seconds
					</p>
				</div>

				<!-- Cron Job -->
				<!--
				  Visual parity: matches Dokploy's "Cron Job" field exactly.
				  Same Input with placeholder "0 0 * * *", same description.
				-->
				<div class="space-y-2">
					<Label>Cron Job</Label>
					<Input
						placeholder="0 0 * * *"
						bind:value={cronJob}
					/>
					<p class="text-sm text-muted-foreground">
						Cron job for cleaning up metrics
					</p>
				</div>

				<!-- Server Retention Days -->
				<!--
				  Visual parity: matches Dokploy's "Server Retention Days" field exactly.
				-->
				<div class="space-y-2">
					<Label>Server Retention Days</Label>
					<Input
						type="number"
						min="1"
						value={retentionDays}
						oninput={(e) => handleNumberInput(e, (v) => (retentionDays = v))}
					/>
					<p class="text-sm text-muted-foreground">
						Number of days to retain server metrics data
					</p>
				</div>

				<!-- Port -->
				<!--
				  Visual parity: matches Dokploy's "Port" field exactly.
				-->
				<div class="flex flex-col justify-center max-sm:items-center space-y-2">
					<Label>Port</Label>
					<Input
						type="number"
						placeholder="4500"
						min="1"
						value={serverPort}
						oninput={(e) => handleNumberInput(e, (v) => (serverPort = v))}
					/>
					<p class="text-sm text-muted-foreground">
						Please set the port for the metrics server
					</p>
				</div>

				<!-- Include Services -->
				<!--
				  Visual parity: matches Dokploy's "Include Services" field exactly.
				  Same Popover + Command pattern, same Badge list with "x" remove buttons.
				-->
				<div class="space-y-2">
					<Label>Include Services</Label>
					<div class="flex flex-col gap-4">
						<div class="flex gap-2">
							<Popover>
								<PopoverTrigger>
									<Button type="button" variant="outline">Add Service</Button>
								</PopoverTrigger>
								<PopoverContent class="w-[300px] p-0" align="start">
									<Command>
										<CommandInput
											placeholder="Search service..."
											bind:value={includeSearch}
										/>
										{#if availableIncludeServices.length === 0}
											<div class="p-4 text-sm text-muted-foreground">
												No services available.
											</div>
										{:else}
											<CommandEmpty>No service found.</CommandEmpty>
											<CommandGroup>
												{#each availableIncludeServices as service}
													<CommandItem
														value={service}
														onclick={() => addIncludeService(service)}
													>
														{service}
													</CommandItem>
												{/each}
											</CommandGroup>
										{/if}
									</Command>
								</PopoverContent>
							</Popover>
						</div>
						<div class="flex flex-wrap gap-2">
							{#each includeServices as service}
								<Badge variant="secondary" class="flex items-center gap-2">
									{service}
									<Button
										type="button"
										variant="ghost"
										size="icon"
										class="h-4 w-4 p-0"
										onclick={() => removeIncludeService(service)}
									>
										<X class="h-3 w-3" />
									</Button>
								</Badge>
							{/each}
							<p class="text-sm text-muted-foreground">
								Services to monitor.
							</p>
						</div>
					</div>
				</div>

				<!-- Exclude Services -->
				<!--
				  Visual parity: matches Dokploy's "Exclude Services" field exactly.
				  Same Popover + Command pattern, same Badge list with "x" remove buttons.
				  Includes special "*" wildcard option.
				-->
				<div class="space-y-2">
					<Label>Exclude Services</Label>
					<div class="flex flex-col gap-4">
						<div class="flex gap-2">
							<Popover>
								<PopoverTrigger>
									<Button type="button" variant="outline">Add Service</Button>
								</PopoverTrigger>
								<PopoverContent class="w-[300px] p-0" align="start">
									<Command>
										<CommandInput
											placeholder="Search service..."
											bind:value={excludeSearch}
										/>
										{#if availableExcludeServices.length === 0}
											<div class="p-4 text-sm text-muted-foreground">
												No services available.
											</div>
										{:else}
											<CommandEmpty>No service found.</CommandEmpty>
											<CommandGroup>
												{#each availableExcludeServices as service}
													<CommandItem
														value={service}
														onclick={() => addExcludeService(service)}
													>
														{service}
													</CommandItem>
												{/each}
											</CommandGroup>
										{/if}
									</Command>
								</PopoverContent>
							</Popover>
						</div>
						<div class="flex flex-wrap gap-2">
							{#each excludeServices as service}
								<Badge variant="secondary" class="flex items-center gap-2">
									{service}
									<Button
										type="button"
										variant="ghost"
										size="icon"
										class="h-4 w-4 p-0"
										onclick={() => removeExcludeService(service)}
									>
										<X class="h-3 w-3" />
									</Button>
								</Badge>
							{/each}
							<p class="text-sm text-muted-foreground">
								Services to exclude from monitoring
							</p>
						</div>
					</div>
				</div>

				<!-- Alert Thresholds -->
				<!--
				  Visual parity: matches Dokploy's threshold fields exactly.
				  Extracted into ThresholdForm sub-component for reusability.
				-->
				<ThresholdForm
					{cpuThreshold}
					{memoryThreshold}
					onCpuChange={(v) => (cpuThreshold = v)}
					onMemoryChange={(v) => (memoryThreshold = v)}
				/>

				<!-- Metrics Token -->
				<!--
				  Visual parity: matches Dokploy's "Metrics Token" field exactly.
				  Same show/hide toggle with Eye/EyeOff icons, same RefreshCw generate button,
				  same relative positioning of the eye button.
				-->
				<div class="space-y-2">
					<Label>Metrics Token</Label>
					<div class="flex gap-2">
						<div class="relative flex-1">
							<Input
								type={showToken ? "text" : "password"}
								placeholder="Enter your metrics token"
								bind:value={token}
							/>
							<Button
								type="button"
								variant="secondary"
								size="icon"
								class="absolute right-0 top-1/2 -translate-y-1/2"
								onclick={() => (showToken = !showToken)}
								title={showToken ? "Hide token" : "Show token"}
							>
								{#if showToken}
									<EyeOff class="h-4 w-4" />
								{:else}
									<Eye class="h-4 w-4" />
								{/if}
							</Button>
						</div>
						<Button
							type="button"
							variant="outline"
							size="icon"
							onclick={() => {
								token = generateToken();
								toast.success("Token generated successfully");
							}}
							title="Generate new token"
						>
							<RefreshCw class="h-4 w-4" />
						</Button>
					</div>
					<p class="text-sm text-muted-foreground">
						Token for authenticating metrics requests
					</p>
				</div>

				<!-- Metrics Callback URL -->
				<!--
				  Visual parity: matches Dokploy's "Metrics Callback URL" field exactly.
				  Same Input with placeholder, same description.
				-->
				<div class="space-y-2">
					<Label>Metrics Callback URL</Label>
					<Input
						placeholder="https://your-callback-url.com"
						bind:value={urlCallback}
					/>
					<p class="text-sm text-muted-foreground">
						URL where metrics will be sent
					</p>
				</div>
			</div>

			<!-- Submit Button -->
			<!--
			  Visual parity: matches Dokploy's save button exactly.
			  Same flex items-center justify-end gap-2 layout, same "Save changes" text,
			  same isLoading state with Spinner.
			-->
			<div class="flex items-center justify-end gap-2">
				<Button type="submit" disabled={updateMutation.isPending}>
					{#if updateMutation.isPending}
						<Loader2 class="size-4 animate-spin mr-1" />
					{/if}
					Save changes
				</Button>
			</div>
		</form>
	</CardContent>
</div>
