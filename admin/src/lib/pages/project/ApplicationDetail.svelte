<script lang="ts">
	import { push } from "svelte-spa-router";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import {
		ArrowLeft,
		Play,
		Square,
		RotateCcw,
		RefreshCw,
		Trash2,
		Globe,
		GitBranch,
		ExternalLink,
		Save,
		Plus,
		X,
		ChevronRight,
		Rocket,
		Hammer,
		Copy,
		Link,
		Shield,
		Terminal,
		HardDrive,
		Radio,
		Lock,
		Cpu,
		MemoryStick,
		Activity,
		ShieldAlert,
	} from "lucide-svelte";
	import {
		Card,
		CardHeader,
		CardTitle,
		CardDescription,
		CardContent,
	} from "$lib/components/ui/card";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Badge } from "$lib/components/ui/badge";
	import { Label } from "$lib/components/ui/label";
	import { Textarea } from "$lib/components/ui/textarea";
	import { Tabs as TabsPrimitive } from "bits-ui";
	import {
		Dialog,
		DialogContent,
		DialogHeader,
		DialogTitle,
		DialogFooter,
		DialogDescription,
	} from "$lib/components/ui/dialog";
	import {
		DropdownMenu,
		DropdownMenuContent,
		DropdownMenuItem,
		DropdownMenuTrigger,
		DropdownMenuSeparator,
	} from "$lib/components/ui/dropdown-menu";
	import {
		Select,
		SelectContent,
		SelectItem,
		SelectTrigger,
		SelectValue,
	} from "$lib/components/ui/select";
	import SourceProviderForm from "$lib/components/SourceProviderForm.svelte";
	import DeploymentLogs from "$lib/components/DeploymentLogs.svelte";
	import TerminalComponent from "$lib/components/Terminal.svelte";
	import MaturityLabel from "$lib/components/shared/MaturityLabel.svelte";
	import { previewDeploymentApi, rollbackApi, volumeBackupApi, type PreviewDeployment, type Rollback, type VolumeBackup } from "$lib/api/client";
	import {
		applicationsApi,
		parseEnvLines,
		deploymentsApi,
		destinationsApi,
		domainsApi,
		mountsApi,
		portsApi,
		schedulesApi,
		securityApi,
		usersApi,
		type Application,
		type AppMonitoringSample,
		type Deployment,
		type Domain,
		type Mount,
		type Port,
		type Schedule,
		type SecurityRule,
		type User,
	} from "$lib/api/client";

	let { params }: { params: { projectId: string; envId: string; serviceId: string } } = $props();
	const projectId = $derived(params.projectId);
	const envId = $derived(params.envId);
	const serviceId = $derived(params.serviceId);

	let activeTab = $state("general");
	let showDelete = $state(false);
	let showAddDomain = $state(false);
	let showDeleteDomain = $state(false);
	let domainToDelete = $state<Domain | null>(null);

	// Build type selector — `value` matches the lowercase form the API
	// returns (`format!("{:?}")` of the entity enum), `send` is the string
	// the API's parse_build_type accepts (heroku/paketo differ in both
	// directions, so neither can round-trip verbatim).
	const buildTypeOptions = [
		{ label: "Dockerfile", value: "dockerfile", send: "dockerfile" },
		{ label: "Nixpacks", value: "nixpacks", send: "nixpacks" },
		{ label: "Static", value: "static", send: "static" },
		{ label: "Railpack", value: "railpack", send: "railpack" },
		{ label: "Heroku", value: "herokubuildpacks", send: "heroku_buildpacks" },
		{ label: "Paketo", value: "paketobuildpacks", send: "paketo_buildpacks" },
	] as const;

	// Domain form state
	let newDomainHost = $state("");
	let newDomainPort = $state(80);
	let newDomainPath = $state("/");
	let newDomainHttps = $state(false);
	let newDomainCertType = $state("none");

	// Env vars editor state
	let envVarKey = $state("");
	let envVarValue = $state("");
	let envVars = $state<Record<string, string>>({});

	// Saved variables load once per application. Without this, the tab opens
	// empty, and saving replaces everything with only what was typed.
	// Build secrets are still not returned by the API.
	$effect(() => {
		const id = serviceId;
		applicationsApi
			.getEnvironment(id)
			.then(({ env }) => {
				if (id === serviceId) envVars = parseEnvLines(env);
			})
			.catch((e) => console.error("Failed to load environment variables", e));
	});

	// Build secrets editor state
	let secretKey = $state("");
	let secretValue = $state("");
	let buildSecrets = $state<Record<string, string>>({});

	// Mounts state
	let showAddMount = $state(false);
	let newMountHostPath = $state("");
	let newMountPath = $state("");
	let newMountType = $state("bind");

	// Ports state (J-10: the wire carries published/target ports)
	let showAddPort = $state(false);
	let newPortPublished = $state(3000);
	let newPortTarget = $state(80);
	let newPortProtocol = $state("tcp");

	// Security state (J-11: basic-auth username/password entries)
	let showAddSecurity = $state(false);
	let newSecurityUsername = $state("");
	let newSecurityPassword = $state("");

	// Resources state (J-16: limits travel the wire as strings)
	let memoryLimit = $state("");
	let cpuLimit = $state("");
	let restartPolicy = $state("none");
	let healthCheckPath = $state("");
	let privileged = $state(false);
	let resourcesInitialized = $state(false);

	// Initialize resources from app data
	$effect(() => {
		if (app && !resourcesInitialized) {
			memoryLimit = app.memory_limit ?? "";
			cpuLimit = app.cpu_limit ?? "";
			resourcesInitialized = true;
		}
	});

	const appQuery = useQuery(() => applicationsApi.get(serviceId));
	const deploymentsQuery = useQuery(() => deploymentsApi.listByApp(serviceId));
	const domainsQuery = useQuery(() => domainsApi.listByApp(serviceId));
	const mountsQuery = useQuery(() => mountsApi.list(serviceId));
	const portsQuery = useQuery(() => portsApi.list(serviceId));
	const securityQuery = useQuery(() => securityApi.list(serviceId));
	const previewQuery = useQuery(() => previewDeploymentApi.listByApp(serviceId));
	const rollbacksQuery = useQuery(() => rollbackApi.list());
	const currentUserQuery = useQuery(() => usersApi.me());
	// plan task 13 — per-app monitoring samples + linked schedules
	const monitoringQuery = useQuery(() => applicationsApi.monitoring(serviceId), 30_000);
	const allSchedulesQuery = useQuery(() => schedulesApi.list());
	const appSchedules = $derived(
		(allSchedulesQuery.data ?? []).filter((s: Schedule) => s.service_id === serviceId),
	);

	let scheduleName = $state("");
	let scheduleCron = $state("");
	let scheduleCommand = $state("");
	const createScheduleMut = useMutation(
		() =>
			schedulesApi.create({
				name: scheduleName,
				cron_expression: scheduleCron,
				schedule_type: "application",
				service_id: serviceId,
				command: scheduleCommand || undefined,
			}),
		{
			onSuccess: () => {
				scheduleName = "";
				scheduleCron = "";
				scheduleCommand = "";
				allSchedulesQuery.refetch();
			},
		},
	);
	const deleteScheduleMut = useMutation(
		(id: string) => schedulesApi.delete(id),
		{ onSuccess: () => allSchedulesQuery.refetch() },
	);
	let runningScheduleId = $state<string | null>(null);
	async function runSchedule(id: string) {
		runningScheduleId = id;
		try {
			await schedulesApi.run(id);
			await deploymentsQuery.refetch();
		} catch (e) {
			console.error("Failed to run schedule", e);
		} finally {
			runningScheduleId = null;
		}
	}

	const monitoringSamples = $derived(monitoringQuery.data ?? []);
	const latestSample = $derived(
		monitoringSamples.length ? monitoringSamples[monitoringSamples.length - 1] : null,
	);
	function formatBytes(bytes: number): string {
		if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(2)} GiB`;
		if (bytes >= 1024 ** 2) return `${(bytes / 1024 ** 2).toFixed(2)} MiB`;
		if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
		return `${bytes} B`;
	}
	function formatSampleTime(iso: string): string {
		return new Date(iso).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit", second: "2-digit" });
	}

	const app = $derived(appQuery.data as Application | null);
	const deployments = $derived((deploymentsQuery.data as Deployment[] | null) || []);
	const domains = $derived((domainsQuery.data as Domain[] | null) || []);
	const previews = $derived((previewQuery.data as PreviewDeployment[] | null) || []);
	const rollbacks = $derived((rollbacksQuery.data as Rollback[] | null) || []);
	const mounts = $derived((mountsQuery.data as Mount[] | null) || []);
	const ports = $derived((portsQuery.data as Port[] | null) || []);
	const securityRules = $derived((securityQuery.data as SecurityRule[] | null) || []);
	const currentUser = $derived(currentUserQuery.data as User | null);
	const canEdit = $derived(currentUser?.is_admin === true);

	const deployMut = useMutation(
		(_v: void) => applicationsApi.deploy(serviceId),
		{
			onSuccess: () => {
				appQuery.refetch();
				deploymentsQuery.refetch();
			},
		},
	);

	const stopMut = useMutation(
		(_v: void) => applicationsApi.stop(serviceId),
		{ onSuccess: () => appQuery.refetch() },
	);

	const startMut = useMutation(
		(_v: void) => applicationsApi.start(serviceId),
		{ onSuccess: () => appQuery.refetch() },
	);

	const redeployMut = useMutation(
		(_v: void) => applicationsApi.redeploy(serviceId),
		{
			onSuccess: () => {
				appQuery.refetch();
				deploymentsQuery.refetch();
			},
		},
	);

	const reloadMut = useMutation(
		(_v: void) => applicationsApi.reload(serviceId),
		{
			onSuccess: () => {
				appQuery.refetch();
				deploymentsQuery.refetch();
			},
		},
	);

	const updateBuildTypeMut = useMutation(
		(buildType: string) => applicationsApi.update(serviceId, { build_type: buildType }),
		{ onSuccess: () => appQuery.refetch() },
	);

	const deleteMut = useMutation(
		(_v: void) => applicationsApi.delete(serviceId),
		{
			onSuccess: () => {
				push(`/dashboard/project/${projectId}/environment/${envId}`);
			},
		},
	);

	const saveEnvMut = useMutation(
		(_v: void) => applicationsApi.saveEnvironment(serviceId, envVars),
		{ onSuccess: () => appQuery.refetch() },
	);

	const saveSecretsMut = useMutation(
		(_v: void) => applicationsApi.update(serviceId, { build_secrets: JSON.stringify(buildSecrets) }),
		{ onSuccess: () => appQuery.refetch() },
	);

	const addDomainMut = useMutation(
		(_v: void) =>
			domainsApi.create({
				host: newDomainHost,
				port: newDomainPort,
				path: newDomainPath || "/",
				https: newDomainHttps,
				application_id: serviceId,
			}),
		{
			onSuccess: () => {
				domainsQuery.refetch();
				showAddDomain = false;
				newDomainHost = "";
				newDomainPort = 80;
				newDomainPath = "/";
				newDomainHttps = false;
				newDomainCertType = "none";
			},
		},
	);

	const deleteDomainMut = useMutation(
		(domainId: string) => domainsApi.delete(domainId),
		{
			onSuccess: () => {
				domainsQuery.refetch();
				showDeleteDomain = false;
				domainToDelete = null;
			},
		},
	);

	const addMountMut = useMutation(
		(_v: void) =>
			mountsApi.create({
				application_id: serviceId,
				host_path: newMountHostPath,
				mount_path: newMountPath,
				mount_type: newMountType,
				// J-12: CreateMountRequest requires service_type
				service_type: "application",
			}),
		{
			onSuccess: () => {
				mountsQuery.refetch();
				showAddMount = false;
				newMountHostPath = "";
				newMountPath = "";
				newMountType = "bind";
			},
		},
	);

	const deleteMountMut = useMutation(
		(mountId: string) => mountsApi.delete(mountId),
		{ onSuccess: () => mountsQuery.refetch() },
	);

	const addPortMut = useMutation(
		(_v: void) =>
			portsApi.create({
				application_id: serviceId,
				published_port: newPortPublished,
				target_port: newPortTarget,
				protocol: newPortProtocol,
			}),
		{
			onSuccess: () => {
				portsQuery.refetch();
				showAddPort = false;
				newPortPublished = 3000;
				newPortTarget = 80;
				newPortProtocol = "tcp";
			},
		},
	);

	const deletePortMut = useMutation(
		(portId: string) => portsApi.delete(portId),
		{ onSuccess: () => portsQuery.refetch() },
	);

	const addSecurityMut = useMutation(
		(_v: void) =>
			securityApi.create({
				application_id: serviceId,
				username: newSecurityUsername,
				password: newSecurityPassword,
			}),
		{
			onSuccess: () => {
				securityQuery.refetch();
				showAddSecurity = false;
				newSecurityUsername = "";
				newSecurityPassword = "";
			},
		},
	);

	const deleteSecurityMut = useMutation(
		(ruleId: string) => securityApi.delete(ruleId),
		{ onSuccess: () => securityQuery.refetch() },
	);

	const saveResourcesMut = useMutation(
		(_v: void) =>
			applicationsApi.update(serviceId, {
				// J-16: UpdateApplicationRequest carries limits as Option<String>
				// — strings on the wire, never numbers. Empty = unlimited (null
				// leaves any stored value untouched BE-side).
				memory_limit: memoryLimit.trim() || null,
				cpu_limit: cpuLimit.trim() || null,
				// restart_policy / health_check_path / privileged are not sent:
				// no backing columns exist (defer R-client-partial) — the
				// controls below are disabled until columns land.
			}),
		{
			onSuccess: () => {
				appQuery.refetch();
				resourcesInitialized = false;
			},
		},
	);

	function statusColor(status: string): string {
		switch (status) {
			case "running":
				return "bg-green-500";
			case "idle":
				return "bg-yellow-500";
			case "error":
				return "bg-red-500";
			case "done":
				return "bg-blue-500";
			default:
				return "bg-gray-400";
		}
	}

	function statusLabel(status: string): string {
		if (!status) return "Idle";
		return status.charAt(0).toUpperCase() + status.slice(1);
	}

	function deploymentStatusColor(status: string | null): string {
		if (!status) return "bg-gray-400";
		switch (status) {
			case "running":
				return "bg-blue-500";
			case "done":
				return "bg-green-500";
			case "error":
				return "bg-red-500";
			default:
				return "bg-gray-400";
		}
	}

	function formatDate(dateStr: string | null): string {
		if (!dateStr) return "-";
		try {
			return new Date(dateStr).toLocaleString();
		} catch {
			return dateStr;
		}
	}

	function domainStatusBadge(domain: Domain) {
		const protocol = domain.https ? "HTTPS" : "HTTP";
		const protocolVariant: "default" | "secondary" = domain.https ? "default" : "secondary";
		const certLabel = domain.certificate_type === "letsencrypt"
			? "Let's Encrypt"
			: domain.certificate_type === "custom"
				? "Custom"
				: "None";
		return { protocol, protocolVariant, certLabel };
	}

	function addEnvVar() {
		if (envVarKey.trim()) {
			envVars = { ...envVars, [envVarKey.trim()]: envVarValue };
			envVarKey = "";
			envVarValue = "";
		}
	}

	function removeEnvVar(key: string) {
		const next = { ...envVars };
		delete next[key];
		envVars = next;
	}

	function addSecret() {
		if (secretKey.trim()) {
			buildSecrets = { ...buildSecrets, [secretKey.trim()]: secretValue };
			secretKey = "";
			secretValue = "";
		}
	}

	function removeSecret(key: string) {
		const next = { ...buildSecrets };
		delete next[key];
		buildSecrets = next;
	}

	const deletePreviewMut = useMutation(
		(id: string) => previewDeploymentApi.delete(id),
		{ onSuccess: () => previewQuery.refetch() },
	);

	const restoreRollbackMut = useMutation(
		(id: string) => rollbackApi.restore(id),
		{ onSuccess: () => rollbacksQuery.refetch() },
	);

	const volumeBackupsQuery = useQuery(() => volumeBackupApi.listByApp(serviceId));
	const volumeBackups = $derived((volumeBackupsQuery.data as VolumeBackup[] | null) || []);

	let showCreateVolumeBackup = $state(false);
	let vbName = $state("");
	let vbVolumeName = $state("");
	let vbPrefix = $state("");
	let vbCron = $state("");
	let vbDestinationId = $state("");
	// J-15: the create body requires a destination_id — pick from the
	// configured S3/destinations.
	const destinationsQuery = useQuery(() => destinationsApi.list());
	const destinations = $derived(destinationsQuery.data ?? []);

	const createVolumeBackupMut = useMutation(
		(_v: void) => volumeBackupApi.create({
			name: vbName,
			volume_name: vbVolumeName,
			// J-15: prefix/app_name/destination_id are required wire fields
			prefix: vbPrefix,
			service_type: "application",
			app_name: app?.app_name ?? "",
			cron_expression: vbCron,
			destination_id: vbDestinationId,
			application_id: serviceId,
		}),
		{
			onSuccess: () => {
				volumeBackupsQuery.refetch();
				showCreateVolumeBackup = false;
				vbName = "";
				vbVolumeName = "";
				vbPrefix = "";
				vbCron = "";
				vbDestinationId = "";
			},
		},
	);

	const deleteVolumeBackupMut = useMutation(
		(id: string) => volumeBackupApi.delete(id),
		{ onSuccess: () => volumeBackupsQuery.refetch() },
	);
</script>

<div class="flex flex-col gap-6">
	<!-- Header -->
	<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
		<div class="flex items-center gap-3">
			<Button
				variant="ghost"
				size="icon"
				onclick={() => push(`/dashboard/project/${projectId}/environment/${envId}`)}
			>
				<ArrowLeft class="size-4" />
			</Button>
			<div class="flex items-center gap-3">
				<span class="flex items-center gap-1.5">
					<span class="size-3 rounded-full {statusColor(app?.application_status || '')}"></span>
				</span>
				<div>
					<h1 class="text-2xl font-bold tracking-tight">{app?.name || "Loading..."}</h1>
					{#if app?.description}
						<p class="text-sm text-muted-foreground">{app.description}</p>
					{/if}
				</div>
			</div>
		</div>
		<div class="flex items-center gap-2">
			<Badge variant="outline" class="font-mono text-xs">
				{app?.application_status || "unknown"}
			</Badge>
			<Button
				size="sm"
				onclick={() => deployMut.mutate()}
				disabled={deployMut.isPending || app?.application_status === "running"}
			>
				<Rocket class="mr-1 size-3" />
				Deploy
			</Button>
			<Button size="sm" variant="outline" onclick={() => reloadMut.mutate()} disabled={reloadMut.isPending}>
				<RefreshCw class="mr-1 size-3" />
				Reload
			</Button>
			<Button size="sm" variant="outline" onclick={() => redeployMut.mutate()} disabled={redeployMut.isPending}>
				<Hammer class="mr-1 size-3" />
				Rebuild
			</Button>
			<DropdownMenu>
				<DropdownMenuTrigger>
					<Button size="sm" variant="outline">Actions</Button>
				</DropdownMenuTrigger>
				<DropdownMenuContent align="end">
					<DropdownMenuItem onclick={() => startMut.mutate()} disabled={startMut.isPending}>
						<Play class="mr-2 size-4" />
						Start
					</DropdownMenuItem>
					<DropdownMenuItem onclick={() => stopMut.mutate()} disabled={stopMut.isPending}>
						<Square class="mr-2 size-4" />
						Stop
					</DropdownMenuItem>
					<DropdownMenuItem onclick={() => redeployMut.mutate()} disabled={redeployMut.isPending}>
						<RotateCcw class="mr-2 size-4" />
						Redeploy
					</DropdownMenuItem>
					<DropdownMenuItem onclick={() => appQuery.refetch()}>
						<RefreshCw class="mr-2 size-4" />
						Refresh
					</DropdownMenuItem>
					<DropdownMenuSeparator />
					<DropdownMenuItem
						class="text-destructive"
						onclick={() => (showDelete = true)}
					>
						<Trash2 class="mr-2 size-4" />
						Delete
					</DropdownMenuItem>
				</DropdownMenuContent>
			</DropdownMenu>
		</div>
	</div>


	<!-- Tabs -->
	<TabsPrimitive.Root value={activeTab} onValueChange={(v: string) => activeTab = v}>
		<TabsPrimitive.List class="inline-flex h-9 items-center justify-center rounded-lg bg-muted p-1 text-muted-foreground">
			<TabsPrimitive.Trigger value="general" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">General</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="domains" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Domains</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="environment" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Environment</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="secrets" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Secrets</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="mounts" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Mounts</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="ports" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Ports</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="security" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Security</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="resources" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Resources</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="deployments" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Deployments</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="preview" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Preview</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="rollbacks" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Rollbacks</TabsPrimitive.Trigger>
				<TabsPrimitive.Trigger value="volume-backups" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Vol. Backups</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="monitoring" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Monitoring</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="schedules" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Schedules</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="logs"  class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Logs</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="terminal" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Terminal</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="advanced" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Advanced</TabsPrimitive.Trigger>
		</TabsPrimitive.List>

		<!-- General Tab -->
		<TabsPrimitive.Content value="general" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<div class="grid grid-cols-1 md:grid-cols-2 gap-6">
				<Card>
					<CardHeader>
						<CardTitle class="text-base">Service Info</CardTitle>
					</CardHeader>
					<CardContent class="space-y-3">
						<div class="flex justify-between text-sm">
							<span class="text-muted-foreground">App Name</span>
							<span class="font-mono">{app?.app_name || "-"}</span>
						</div>
						<div class="flex justify-between text-sm">
							<span class="text-muted-foreground">Status</span>
							<div class="flex items-center gap-1.5">
								<span class="size-2 rounded-full {statusColor(app?.application_status || '')}"></span>
								<span>{statusLabel(app?.application_status || '')}</span>
							</div>
						</div>
						<div class="flex justify-between text-sm items-center">
							<span class="text-muted-foreground flex items-center gap-2">
								Build Type
								<MaturityLabel feature="builds" compact />
							</span>
							{#if canEdit}
								<div class="flex items-center gap-2">
									<select
										class="h-8 text-xs rounded-md border border-input bg-background px-2"
										value={buildTypeOptions.find((o) => o.value === app?.build_type)?.send ?? "nixpacks"}
										onchange={(e) => {
											const val = (e.target as HTMLSelectElement).value;
											updateBuildTypeMut.mutate(val);
										}}
									>
										{#each buildTypeOptions as bt}
											<option value={bt.send} selected={app?.build_type === bt.value}>{bt.label}</option>
										{/each}
									</select>
									{#if updateBuildTypeMut.isPending}
										<span class="text-xs text-muted-foreground">Saving...</span>
									{/if}
									{#if updateBuildTypeMut.isSuccess}
										<span class="text-xs text-emerald-600">Saved</span>
									{/if}
									{#if updateBuildTypeMut.isError}
										<span class="text-xs text-red-500" title={updateBuildTypeMut.error ?? ""}>Failed</span>
									{/if}
								</div>
							{:else}
								<Badge variant="secondary">{buildTypeOptions.find((o) => o.value === app?.build_type)?.label ?? app?.build_type ?? "-"}</Badge>
							{/if}
						</div>
						<div class="flex justify-between text-sm">
							<span class="text-muted-foreground">Source Type</span>
							<Badge variant="secondary">{app?.source_type || "-"}</Badge>
						</div>
						<div class="flex justify-between text-sm">
							<span class="text-muted-foreground">Created</span>
							<span>{formatDate(app?.created_at || null)}</span>
						</div>
					</CardContent>
				</Card>

				<Card>
					<CardHeader>
						<CardTitle class="text-base">Source</CardTitle>
					</CardHeader>
					<CardContent class="space-y-3">
						{#if app}
							<SourceProviderForm application={app} onUpdate={() => appQuery.refetch()} />
						{:else}
							<p class="text-sm text-muted-foreground">Loading...</p>
						{/if}
					</CardContent>
				</Card>
			</div>
		</TabsPrimitive.Content>


		<!-- Domains Tab -->
		<TabsPrimitive.Content value="domains" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader class="flex flex-row items-center justify-between">
					<div>
						<CardTitle class="text-base">Domains</CardTitle>
						<CardDescription class="text-sm text-muted-foreground">Manage custom domains for this application.</CardDescription>
					</div>
					<Button
						size="sm"
						onclick={() => (showAddDomain = true)}
					>
						<Plus class="mr-1 size-3" />
						Add Domain
					</Button>
				</CardHeader>
				<CardContent>
					{#if domains.length === 0}
						<div class="flex flex-col items-center justify-center py-12 text-center">
							<Globe class="size-10 text-muted-foreground mb-3" />
							<p class="text-sm font-medium text-muted-foreground">No domains configured</p>
							<p class="text-xs text-muted-foreground mt-1">
								Add a custom domain to make your application accessible via a URL.
							</p>
						</div>
					{:else}
						<div class="space-y-3">
							{#each domains as domain (domain.id)}
								{@const status = domainStatusBadge(domain)}
								<div class="flex items-center justify-between rounded-lg border p-4">
									<div class="flex items-center gap-3">
										<Globe class="size-4 text-muted-foreground" />
										<div>
											<div class="flex items-center gap-2">
												<span class="text-sm font-medium font-mono">{domain.host}</span>
												{#if domain.path && domain.path !== "/"}
													<span class="text-sm text-muted-foreground font-mono">{domain.path}</span>
												{/if}
												{#if domain.port !== 80 && domain.port !== 443}
													<span class="text-xs text-muted-foreground">:{domain.port}</span>
												{/if}
											</div>
											<div class="flex items-center gap-2 mt-1">
												<Badge variant={status.protocolVariant}>{status.protocol}</Badge>
												<Badge variant="outline">{status.certLabel}</Badge>
											</div>
										</div>
									</div>
									<Button
										variant="ghost"
										size="icon"
										class="size-8 text-muted-foreground hover:text-destructive"
										onclick={() => {
											domainToDelete = domain;
											showDeleteDomain = true;
										}}
									>
										<Trash2 class="size-4" />
									</Button>
								</div>
							{/each}
						</div>
					{/if}
				</CardContent>
			</Card>
		</TabsPrimitive.Content>
		<!-- Environment Tab -->
		<TabsPrimitive.Content value="environment" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader class="flex flex-row items-center justify-between">
					<CardTitle class="text-base">Environment Variables</CardTitle>
					<Button
						size="sm"
						onclick={() => saveEnvMut.mutate()}
						disabled={saveEnvMut.isPending}
					>
						<Save class="mr-2 size-4" />
						{saveEnvMut.isPending ? "Saving..." : "Save"}
					</Button>
				</CardHeader>
				<CardContent>
					<div class="flex flex-col gap-3">
						{#each Object.entries(envVars) as [key, value] (key)}
							<div class="flex items-center gap-2">
								<input value="{key}" class="flex-1 font-mono text-sm h-9 w-full rounded-md border border-input bg-transparent px-3 py-1" disabled />
								<input value="{value}" class="flex-1 font-mono text-sm h-9 w-full rounded-md border border-input bg-transparent px-3 py-1" disabled />
								<Button
									variant="ghost"
									size="icon"
									class="size-8"
									onclick={() => removeEnvVar(key)}
								>
									<X class="size-4" />
								</Button>
							</div>
						{/each}
						<div class="flex items-center gap-2 pt-3 border-t">
							<Input
								placeholder="KEY"
								class="flex-1 font-mono text-sm"
								bind:value={envVarKey}
							/>
							<Input
								placeholder="value"
								class="flex-1 font-mono text-sm"
								bind:value={envVarValue}
							/>
							<Button
								variant="outline"
								size="icon"
								class="size-8"
								onclick={addEnvVar}
								disabled={!envVarKey.trim()}
							>
								<Plus class="size-4" />
							</Button>
						</div>
					</div>
					{#if Object.keys(envVars).length === 0}
						<p class="text-sm text-muted-foreground text-center py-8">
							No environment variables configured.
						</p>
					{/if}
				</CardContent>
			</Card>
		</TabsPrimitive.Content>


		<!-- Secrets Tab -->
		<TabsPrimitive.Content value="secrets" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader class="flex flex-row items-center justify-between">
					<CardTitle class="text-base">Build Secrets</CardTitle>
					<Button
						size="sm"
						onclick={() => saveSecretsMut.mutate()}
						disabled={saveSecretsMut.isPending}
					>
						<Save class="mr-2 size-4" />
						{saveSecretsMut.isPending ? "Saving..." : "Save"}
					</Button>
				</CardHeader>
				<CardContent>
					<div class="flex flex-col gap-3">
						{#each Object.entries(buildSecrets) as [key, value] (key)}
							<div class="flex items-center gap-2">
								<input value={key} class="flex-1 font-mono text-sm h-9 w-full rounded-md border border-input bg-transparent px-3 py-1" disabled />
								<input type="password" value={value} class="flex-1 font-mono text-sm h-9 w-full rounded-md border border-input bg-transparent px-3 py-1" disabled />
								<Button
									variant="ghost"
									size="icon"
									class="size-8"
									onclick={() => removeSecret(key)}
								>
									<X class="size-4" />
								</Button>
							</div>
						{/each}
						<div class="flex items-center gap-2 pt-3 border-t">
							<Input
								placeholder="SECRET_KEY"
								class="flex-1 font-mono text-sm"
								bind:value={secretKey}
							/>
							<Input
								type="password"
								placeholder="secret value"
								class="flex-1 font-mono text-sm"
								bind:value={secretValue}
							/>
							<Button
								variant="outline"
								size="icon"
								class="size-8"
								onclick={addSecret}
								disabled={!secretKey.trim()}
							>
								<Plus class="size-4" />
							</Button>
						</div>
					</div>
					{#if Object.keys(buildSecrets).length === 0}
						<p class="text-sm text-muted-foreground text-center py-8">
							No build secrets configured. Build secrets are available during the build process but not at runtime.
						</p>
					{/if}
				</CardContent>
			</Card>
		</TabsPrimitive.Content>

		<!-- Mounts Tab -->
		<TabsPrimitive.Content value="mounts" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader class="flex flex-row items-center justify-between">
					<div>
						<CardTitle class="text-base">Mounts</CardTitle>
						<CardDescription class="text-sm text-muted-foreground">Manage volume and bind mounts for this application.</CardDescription>
					</div>
					<Button
						size="sm"
						onclick={() => (showAddMount = true)}
					>
						<Plus class="mr-1 size-3" />
						Add Mount
					</Button>
				</CardHeader>
				<CardContent>
					{#if mounts.length === 0}
						<div class="flex flex-col items-center justify-center py-12 text-center">
							<HardDrive class="size-10 text-muted-foreground mb-3" />
							<p class="text-sm font-medium text-muted-foreground">No mounts configured</p>
							<p class="text-xs text-muted-foreground mt-1">
								Add a volume or bind mount to persist data or share files with the container.
							</p>
						</div>
					{:else}
						<div class="space-y-3">
							{#each mounts as mount (mount.id)}
								<div class="flex items-center justify-between rounded-lg border p-4">
									<div class="flex items-center gap-3">
										<HardDrive class="size-4 text-muted-foreground" />
										<div>
											<div class="flex items-center gap-2">
												<span class="text-sm font-medium font-mono">{mount.host_path}</span>
												<ChevronRight class="size-3 text-muted-foreground" />
												<span class="text-sm font-mono text-muted-foreground">{mount.mount_path}</span>
											</div>
											<div class="flex items-center gap-2 mt-1">
												<Badge variant="outline">{mount.mount_type}</Badge>
											</div>
										</div>
									</div>
									<Button
										variant="ghost"
										size="icon"
										class="size-8 text-muted-foreground hover:text-destructive"
										onclick={() => deleteMountMut.mutate(mount.id)}
									>
										<Trash2 class="size-4" />
									</Button>
								</div>
							{/each}
						</div>
					{/if}
				</CardContent>
			</Card>
		</TabsPrimitive.Content>

		<!-- Ports Tab -->
		<TabsPrimitive.Content value="ports" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader class="flex flex-row items-center justify-between">
					<div>
						<CardTitle class="text-base">Ports</CardTitle>
						<CardDescription class="text-sm text-muted-foreground">Manage port mappings for this application.</CardDescription>
					</div>
					<Button
						size="sm"
						onclick={() => (showAddPort = true)}
					>
						<Plus class="mr-1 size-3" />
						Add Port
					</Button>
				</CardHeader>
				<CardContent>
					{#if ports.length === 0}
						<div class="flex flex-col items-center justify-center py-12 text-center">
							<Radio class="size-10 text-muted-foreground mb-3" />
							<p class="text-sm font-medium text-muted-foreground">No ports configured</p>
							<p class="text-xs text-muted-foreground mt-1">
								Add port mappings to expose container ports on the host.
							</p>
						</div>
					{:else}
						<div class="space-y-3">
							{#each ports as port (port.id)}
								<div class="flex items-center justify-between rounded-lg border p-4">
									<div class="flex items-center gap-3">
										<Radio class="size-4 text-muted-foreground" />
										<div>
											<div class="flex items-center gap-2">
												<span class="text-sm font-medium font-mono">{port.published_port}</span>
												<ChevronRight class="size-3 text-muted-foreground" />
												<span class="text-sm font-mono text-muted-foreground">{port.target_port}</span>
											</div>
											<div class="flex items-center gap-2 mt-1">
												<Badge variant="outline">{port.protocol.toUpperCase()}</Badge>
												{#if port.publish_mode}
													<Badge variant="secondary">{port.publish_mode}</Badge>
												{/if}
											</div>
										</div>
									</div>
									<Button
										variant="ghost"
										size="icon"
										class="size-8 text-muted-foreground hover:text-destructive"
										onclick={() => deletePortMut.mutate(port.id)}
									>
										<Trash2 class="size-4" />
									</Button>
								</div>
							{/each}
						</div>
					{/if}
				</CardContent>
			</Card>
		</TabsPrimitive.Content>

		<!-- Security Tab -->
		<TabsPrimitive.Content value="security" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader class="flex flex-row items-center justify-between">
					<div>
						<CardTitle class="text-base">Security</CardTitle>
						<CardDescription class="text-sm text-muted-foreground">Basic-auth users protecting this application.</CardDescription>
					</div>
					<Button
						size="sm"
						onclick={() => (showAddSecurity = true)}
					>
						<Plus class="mr-1 size-3" />
						Add User
					</Button>
				</CardHeader>
				<CardContent>
					{#if securityRules.length === 0}
						<div class="flex flex-col items-center justify-center py-12 text-center">
							<Lock class="size-10 text-muted-foreground mb-3" />
							<p class="text-sm font-medium text-muted-foreground">No security users configured</p>
							<p class="text-xs text-muted-foreground mt-1">
								Add basic-auth users to protect this application with a username and password.
							</p>
						</div>
					{:else}
						<div class="space-y-3">
							{#each securityRules as rule (rule.id)}
								<div class="flex items-center justify-between rounded-lg border p-4">
									<div class="flex items-center gap-3">
										<Lock class="size-4 text-muted-foreground" />
										<div>
											<div class="flex items-center gap-2">
												<span class="text-sm font-medium">{rule.username}</span>
											</div>
											<div class="flex items-center gap-2 mt-1">
												<span class="text-xs text-muted-foreground">
													Basic auth user{rule.created_at ? ` · added ${formatDate(rule.created_at)}` : ""}
												</span>
											</div>
										</div>
									</div>
									<Button
										variant="ghost"
										size="icon"
										class="size-8 text-muted-foreground hover:text-destructive"
										onclick={() => deleteSecurityMut.mutate(rule.id)}
									>
										<Trash2 class="size-4" />
									</Button>
								</div>
							{/each}
						</div>
					{/if}
				</CardContent>
			</Card>
		</TabsPrimitive.Content>


			<!-- Resources Tab -->
			<TabsPrimitive.Content value="resources" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
				<Card>
					<CardHeader>
						<CardTitle class="text-base">Resources</CardTitle>
						<CardDescription class="text-sm text-muted-foreground">Configure CPU, memory, restart policy, health checks, and container capabilities.</CardDescription>
						<MaturityLabel feature="resource-limits" />
					</CardHeader>
					<CardContent class="space-y-6">
						<div class="rounded-md border border-blue-200 bg-blue-50 p-3 text-sm text-blue-800">
							Remember to redeploy the application after changing resources for the changes to take effect.
						</div>

						<div class="grid grid-cols-1 md:grid-cols-2 gap-6">
							<div class="space-y-2">
								<div class="flex items-center gap-2">
									<Label for="memory-limit" class="text-sm font-medium">Memory Limit</Label>
									<span class="text-xs text-muted-foreground">(MB)</span>
								</div>
								<Input
									id="memory-limit"
									type="text"
									inputmode="decimal"
									placeholder="512"
									bind:value={memoryLimit}
								/>
								<p class="text-xs text-muted-foreground">Memory limit in megabytes. Leave empty for unlimited.</p>
							</div>

							<div class="space-y-2">
								<div class="flex items-center gap-2">
									<Label for="cpu-limit" class="text-sm font-medium">CPU Limit</Label>
									<span class="text-xs text-muted-foreground">(cores)</span>
								</div>
								<Input
									id="cpu-limit"
									type="text"
									inputmode="decimal"
									placeholder="1.0"
									bind:value={cpuLimit}
								/>
								<p class="text-xs text-muted-foreground">CPU limit in cores (e.g. "0.5"). Leave empty for unlimited.</p>
							</div>

							<div class="space-y-2">
								<Label class="text-sm font-medium">Restart Policy</Label>
								<select
									disabled
									title="Not yet supported — no backing column"
									class="h-9 w-full rounded-md border border-input bg-background px-3 text-sm"
									value={restartPolicy}
									onchange={(e) => restartPolicy = (e.target as HTMLSelectElement).value}
								>
									<option value="">Select restart policy</option>
									<option value="none" selected={restartPolicy === "none"}>No restart</option>
									<option value="on-failure" selected={restartPolicy === "on-failure"}>On failure</option>
									<option value="always" selected={restartPolicy === "always"}>Always</option>
									<option value="unless-stopped" selected={restartPolicy === "unless-stopped"}>Unless stopped</option>
								</select>
								<p class="text-xs text-muted-foreground">Controls when the container is restarted after exiting. (Not yet supported.)</p>
							</div>

							<div class="space-y-2">
								<Label for="health-check-path" class="text-sm font-medium">Health Check Path</Label>
								<Input
									id="health-check-path"
									placeholder="/health"
									disabled
									title="Not yet supported — no backing column"
									bind:value={healthCheckPath}
								/>
								<p class="text-xs text-muted-foreground">HTTP path for health checks (e.g., /health, /api/healthz). (Not yet supported.)</p>
							</div>
						</div>

						<div class="flex items-center justify-between rounded-lg border p-4">
							<div class="space-y-0.5">
								<Label for="privileged-toggle" class="text-sm font-medium">Privileged Mode</Label>
								<p class="text-xs text-muted-foreground">Give the container full access to the host system. This is a security risk and should only be enabled when necessary.</p>
							</div>
							<button
								id="privileged-toggle"
								type="button"
								role="switch"
								disabled
								title="Not yet supported — no backing column"
								aria-checked={privileged}
								class="relative inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full border-2 border-transparent shadow-sm transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:cursor-not-allowed disabled:opacity-50 {privileged ? 'bg-primary' : 'bg-input'}"
								onclick={() => (privileged = !privileged)}
							>
								<span class="pointer-events-none block size-4 rounded-full bg-background shadow-lg ring-0 transition-transform {privileged ? 'translate-x-4' : 'translate-x-0'}"></span>
							</button>
						</div>

						<div class="flex justify-end">
							<Button
								onclick={() => saveResourcesMut.mutate()}
								disabled={saveResourcesMut.isPending}
							>
								<Save class="mr-2 size-4" />
								{saveResourcesMut.isPending ? "Saving..." : "Save Resources"}
							</Button>
						</div>
					</CardContent>
				</Card>
			</TabsPrimitive.Content>
		<!-- Deployments Tab -->
		<TabsPrimitive.Content value="deployments" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader>
					<CardTitle class="text-base">Deployment History</CardTitle>
				</CardHeader>
				<CardContent>
					{#if deployments.length === 0}
						<p class="text-sm text-muted-foreground text-center py-8">
							No deployments yet. Click "Deploy" to create your first deployment.
						</p>
					{:else}
						<div class="space-y-3">
							{#each deployments as dep (dep.id)}
								<div class="flex items-center justify-between rounded-lg border p-4">
									<div class="flex items-center gap-3">
										<span class="size-2.5 rounded-full {deploymentStatusColor(dep.status)}"></span>
										<div>
											<p class="text-sm font-medium">{dep.title}</p>
											<p class="text-xs text-muted-foreground">
												{formatDate(dep.created_at)}
												{#if dep.finished_at}
													<ChevronRight class="inline size-3 mx-1" />
													{formatDate(dep.finished_at)}
												{/if}
											</p>
										</div>
									</div>
									<div class="flex items-center gap-2">
										<Badge variant="secondary">
											{dep.status || "pending"}
										</Badge>
										{#if dep.error_message}
											<span class="text-xs text-destructive max-w-xs truncate" title="{dep.error_message}">
												{dep.error_message}
											</span>
										{/if}
									</div>
								</div>
							{/each}
						</div>
					{/if}
				</CardContent>
			</Card>
		</TabsPrimitive.Content>

		<!-- Preview Deployments Tab -->
		<TabsPrimitive.Content value="preview" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader>
					<CardTitle class="text-base">Preview Deployments</CardTitle>
					<MaturityLabel feature="preview-deployments" />
				</CardHeader>
				<CardContent>
					{#if previews.length === 0}
						<p class="text-sm text-muted-foreground text-center py-8">
							No preview deployments. Preview deployments are created automatically from pull requests.
						</p>
					{:else}
						<div class="space-y-3">
							{#each previews as preview (preview.id)}
								<div class="flex items-center justify-between rounded-lg border p-4">
									<div>
										<p class="text-sm font-medium">
											{#if preview.pull_request_url}
												<a href={preview.pull_request_url} target="_blank" rel="noopener" class="text-blue-600 hover:underline">
													PR #{preview.pull_request_number}: {preview.pull_request_title}
												</a>
											{:else}
												PR #{preview.pull_request_number}: {preview.pull_request_title}
											{/if}
										</p>
										<p class="text-xs text-muted-foreground">
											Branch: {preview.branch} · {formatDate(preview.created_at)}
										</p>
									</div>
									<div class="flex items-center gap-2">
										<Badge variant="secondary">{preview.status}</Badge>
										<Button variant="ghost" size="sm" onclick={() => deletePreviewMut.mutate(preview.id)}>
											<Trash2 class="size-4" />
										</Button>
									</div>
								</div>
							{/each}
						</div>
					{/if}
				</CardContent>
			</Card>
		</TabsPrimitive.Content>

		<!-- Rollbacks Tab -->
		<TabsPrimitive.Content value="rollbacks" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader>
					<CardTitle class="text-base">Rollbacks</CardTitle>
				</CardHeader>
				<CardContent>
					{#if rollbacks.length === 0}
						<p class="text-sm text-muted-foreground text-center py-8">
							No rollbacks available. Rollbacks are created automatically with each deployment.
						</p>
					{:else}
						<div class="space-y-3">
							{#each rollbacks as rb (rb.id)}
								<div class="flex items-center justify-between rounded-lg border p-4">
									<div>
										<p class="text-sm font-medium">
											{#if rb.version !== null}
												v{rb.version}
											{:else}
												Snapshot
											{/if}
										</p>
										<p class="text-xs text-muted-foreground">
											{#if rb.image}
												<span class="font-mono">{rb.image}</span> ·
											{/if}
											{formatDate(rb.created_at)}
										</p>
									</div>
									<Button
										variant="outline"
										size="sm"
										onclick={() => restoreRollbackMut.mutate(rb.id)}
										disabled={restoreRollbackMut.isPending}
									>
										<RotateCcw class="size-3.5 mr-1" />
										Restore
									</Button>
								</div>
							{/each}
						</div>
					{/if}
				</CardContent>
			</Card>
		</TabsPrimitive.Content>

		<!-- Volume Backups Tab -->
		<TabsPrimitive.Content value="volume-backups" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader class="flex flex-row items-center justify-between">
					<div>
						<CardTitle class="text-base">Volume Backups</CardTitle>
						<CardDescription>Schedule volume backups to run automatically at specified intervals</CardDescription>
					</div>
					<Button size="sm" onclick={() => { showCreateVolumeBackup = true; vbName = ""; vbVolumeName = ""; vbCron = ""; }}>
						<Plus class="mr-1 size-3" /> Add Backup
					</Button>
				</CardHeader>
				<CardContent>
					{#if volumeBackupsQuery.isLoading}
						<div class="space-y-3">
							{#each Array(3) as _}
								<div class="h-14 bg-muted/30 rounded animate-pulse"></div>
							{/each}
						</div>
					{:else if volumeBackups.length === 0}
						<div class="flex flex-col items-center justify-center py-12 text-center">
							<HardDrive class="size-8 text-muted-foreground/40 mb-3" />
							<p class="text-sm text-muted-foreground">No volume backups configured.</p>
							<p class="text-xs text-muted-foreground mt-1">Create a volume backup to protect your application data.</p>
						</div>
					{:else}
						<div class="rounded-lg border">
							<table class="w-full text-sm">
								<thead>
									<tr class="border-b bg-muted/30">
										<th class="text-left font-medium px-4 py-2.5 text-muted-foreground">Name</th>
										<th class="text-left font-medium px-4 py-2.5 text-muted-foreground">Volume</th>
										<th class="text-left font-medium px-4 py-2.5 text-muted-foreground">Schedule</th>
										<th class="text-left font-medium px-4 py-2.5 text-muted-foreground">Status</th>
										<th class="text-right font-medium px-4 py-2.5 text-muted-foreground">Actions</th>
									</tr>
								</thead>
								<tbody class="divide-y">
									{#each volumeBackups as vb (vb.id)}
										<tr class="hover:bg-muted/40 transition-colors">
											<td class="px-4 py-3 font-medium text-xs">{vb.name}</td>
											<td class="px-4 py-3 font-mono text-xs">{vb.volume_name}</td>
											<td class="px-4 py-3 font-mono text-xs">{vb.cron_expression}</td>
											<td class="px-4 py-3">
												<span class="inline-flex items-center gap-1.5">
													<span class="size-2 rounded-full {vb.enabled ? 'bg-emerald-500' : 'bg-muted-foreground/40'}"></span>
													{vb.enabled ? "Active" : "Inactive"}
												</span>
											</td>
											<td class="px-4 py-3 text-right">
												<Button variant="ghost" size="sm" onclick={() => deleteVolumeBackupMut.mutate(vb.id)}>
													<Trash2 class="size-4 text-destructive" />
												</Button>
											</td>
										</tr>
									{/each}
								</tbody>
							</table>
						</div>
					{/if}
				</CardContent>
			</Card>
		</TabsPrimitive.Content>

		<!-- Logs Tab -->
		<TabsPrimitive.Content value="logs" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			{#if deployments.length > 0}
				<DeploymentLogs deploymentId={deployments[0].id} />
			{:else}
				<p class="text-sm text-muted-foreground">No deployments yet. Deploy the application to see logs.</p>
			{/if}
		</TabsPrimitive.Content>

		<!-- Monitoring Tab (plan task 13) -->
		<TabsPrimitive.Content value="monitoring" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			{#if monitoringQuery.isLoading}
				<p class="text-sm text-muted-foreground">Loading monitoring samples...</p>
			{:else if !monitoringSamples.length}
				<div class="flex flex-col items-center justify-center gap-3 py-16 text-center text-sm text-muted-foreground">
					<Activity class="size-8 opacity-40" />
					<span>No monitoring samples yet. Samples are collected every 5 minutes by the monitoring sampler.</span>
				</div>
			{:else}
				{#if latestSample}
					{@const memPct = latestSample.memory_limit_bytes > 0
						? (latestSample.memory_bytes / latestSample.memory_limit_bytes) * 100
						: 0}
					<div class="grid grid-cols-1 sm:grid-cols-3 gap-4 mb-6">
						<Card>
							<CardContent class="pt-6">
								<div class="flex items-center gap-2 text-sm text-muted-foreground"><Cpu class="size-4" /> CPU</div>
								<p class="text-2xl font-semibold tabular-nums">{latestSample.cpu_percent.toFixed(1)}%</p>
							</CardContent>
						</Card>
						<Card>
							<CardContent class="pt-6">
								<div class="flex items-center gap-2 text-sm text-muted-foreground"><MemoryStick class="size-4" /> Memory</div>
								<p class="text-2xl font-semibold tabular-nums">{memPct.toFixed(1)}%</p>
								<p class="text-xs text-muted-foreground">{formatBytes(latestSample.memory_bytes)} / {formatBytes(latestSample.memory_limit_bytes)}</p>
							</CardContent>
						</Card>
						<Card>
							<CardContent class="pt-6">
								<div class="flex items-center gap-2 text-sm text-muted-foreground"><Activity class="size-4" /> Network (total)</div>
								<p class="text-lg font-semibold tabular-nums">↓ {formatBytes(latestSample.network_rx_bytes)}</p>
								<p class="text-lg font-semibold tabular-nums">↑ {formatBytes(latestSample.network_tx_bytes)}</p>
							</CardContent>
						</Card>
					</div>
				{/if}
				<div class="rounded-xl border overflow-hidden">
					<div class="grid grid-cols-[150px_100px_1fr_1fr] gap-4 px-5 py-3 border-b text-xs text-muted-foreground font-medium uppercase tracking-wider bg-muted/40">
						<span>Time</span>
						<span>CPU</span>
						<span>Memory</span>
						<span>Network ↓ / ↑</span>
					</div>
					<div class="divide-y max-h-[400px] overflow-y-auto">
						{#each [...monitoringSamples].reverse().slice(0, 100) as sample (sample.timestamp)}
							<div class="grid grid-cols-[150px_100px_1fr_1fr] gap-4 px-5 py-2.5 items-center text-sm">
								<span class="text-muted-foreground tabular-nums">{formatSampleTime(sample.timestamp)}</span>
								<span class="tabular-nums">{sample.cpu_percent.toFixed(1)}%</span>
								<span class="tabular-nums text-muted-foreground">
									{formatBytes(sample.memory_bytes)}{sample.memory_limit_bytes > 0 ? ` / ${formatBytes(sample.memory_limit_bytes)}` : ""}
								</span>
								<span class="tabular-nums text-muted-foreground">{formatBytes(sample.network_rx_bytes)} / {formatBytes(sample.network_tx_bytes)}</span>
							</div>
						{/each}
					</div>
				</div>
			{/if}
		</TabsPrimitive.Content>

		<!-- Schedules Tab (plan task 13) -->
		<TabsPrimitive.Content value="schedules" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<div class="flex flex-col gap-6">
				<div class="grid grid-cols-1 md:grid-cols-4 gap-3 items-end">
					<div class="grid gap-2">
						<Label for="app-schedule-name">Name</Label>
						<Input id="app-schedule-name" placeholder="Nightly deploy" bind:value={scheduleName} />
					</div>
					<div class="grid gap-2">
						<Label for="app-schedule-cron">Cron</Label>
						<Input id="app-schedule-cron" placeholder="0 3 * * *" bind:value={scheduleCron} />
					</div>
					<div class="grid gap-2">
						<Label for="app-schedule-command">Command <span class="text-muted-foreground text-xs">(optional)</span></Label>
						<Input id="app-schedule-command" bind:value={scheduleCommand} />
					</div>
					<Button
						variant="outline"
						onclick={() => createScheduleMut.mutate()}
						disabled={!scheduleName || !scheduleCron || createScheduleMut.isPending}
					>
						<Plus class="size-4" />
						{createScheduleMut.isPending ? "Adding..." : "Add Schedule"}
					</Button>
				</div>
				{#if createScheduleMut.isError}
					<p class="text-sm text-destructive">{createScheduleMut.error}</p>
				{/if}

				{#if appSchedules.length === 0}
					<div class="flex flex-col items-center justify-center gap-3 py-16 text-center text-sm text-muted-foreground">
						<ChevronRight class="size-8 opacity-40" />
						<span>No schedules linked to this application.</span>
					</div>
				{:else}
					<div class="rounded-xl border overflow-hidden">
						<div class="grid grid-cols-[1fr_160px_120px_100px] gap-4 px-5 py-3 border-b text-xs text-muted-foreground font-medium uppercase tracking-wider bg-muted/40">
							<span>Name</span>
							<span>Cron</span>
							<span>Command</span>
							<span class="text-right">Actions</span>
						</div>
						<div class="divide-y">
							{#each appSchedules as schedule (schedule.id)}
								<div class="grid grid-cols-[1fr_160px_120px_100px] gap-4 px-5 py-3.5 items-center hover:bg-muted/40 transition-colors">
									<span class="text-sm font-medium">{schedule.name}</span>
									<code class="text-xs bg-muted px-1.5 py-0.5 rounded w-fit">{schedule.cron_expression}</code>
									<span class="text-xs text-muted-foreground truncate">{schedule.command ?? "deploy"}</span>
									<span class="flex justify-end gap-1">
										<Button variant="ghost" size="icon" class="size-8" onclick={() => runSchedule(schedule.id)} disabled={runningScheduleId === schedule.id} aria-label="Run schedule now" title="Run now">
											<Play class="size-4" />
										</Button>
										<Button variant="ghost" size="icon" class="size-8" onclick={() => deleteScheduleMut.mutate(schedule.id)} aria-label="Delete schedule" title="Delete">
											<Trash2 class="size-4 text-destructive" />
										</Button>
									</span>
								</div>
							{/each}
						</div>
					</div>
				{/if}
			</div>
		</TabsPrimitive.Content>

		<!-- Advanced Tab -->

		<!-- Terminal Tab -->
		<TabsPrimitive.Content value="terminal" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			{#if app?.server_id}
				{@const wsProto = typeof window !== 'undefined' && window.location.protocol === 'https:' ? 'wss:' : 'ws:'}
				<TerminalComponent wsUrl={`${wsProto}//${window.location.host}/ws/terminal?server_id=${app.server_id}`} />
			{:else}
				<p class="text-sm text-muted-foreground">No server assigned. Assign a server to enable terminal access.</p>
			{/if}
		</TabsPrimitive.Content>
		<TabsPrimitive.Content value="advanced" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<div class="grid grid-cols-1 md:grid-cols-2 gap-6">
				<Card>
					<CardHeader>
						<CardTitle class="text-base">Service Details</CardTitle>
					</CardHeader>
					<CardContent class="space-y-3">
						<div class="flex justify-between text-sm">
							<span class="text-muted-foreground">ID</span>
							<span class="font-mono text-xs">{app?.id}</span>
						</div>
						<div class="flex justify-between text-sm">
							<span class="text-muted-foreground">App Name</span>
							<span class="font-mono">{app?.app_name}</span>
						</div>
						<div class="flex justify-between text-sm">
							<span class="text-muted-foreground">Environment ID</span>
							<span class="font-mono text-xs">{app?.environment_id}</span>
						</div>
						<div class="flex justify-between text-sm">
							<span class="text-muted-foreground">Server ID</span>
							<span class="font-mono text-xs">{app?.server_id || "Local"}</span>
						</div>
					</CardContent>
				</Card>

				<Card>
					<CardHeader>
						<CardTitle class="text-base text-destructive">Danger Zone</CardTitle>
					</CardHeader>
					<CardContent>
						<p class="text-sm text-muted-foreground mb-4">
							Permanently delete this application and all associated resources.
						</p>
						<Button variant="destructive" onclick={() => (showDelete = true)}>
							<Trash2 class="mr-2 size-4" />
							Delete Application
						</Button>
					</CardContent>
				</Card>
			</div>
		</TabsPrimitive.Content>
	</TabsPrimitive.Root>
</div>

<!-- Delete Confirmation -->
<Dialog bind:open={showDelete}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Delete Application</DialogTitle>
			<DialogDescription>
				Are you sure you want to delete <strong>{app?.name}</strong>?
				This will remove all deployments, environment variables, and configurations.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<Button variant="outline" onclick={() => (showDelete = false)}>Cancel</Button>
			<Button
				variant="destructive"
				onclick={() => deleteMut.mutate()}
				disabled={deleteMut.isPending}
			>
				{deleteMut.isPending ? "Deleting..." : "Delete Application"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Add Domain Dialog -->
<Dialog open={showAddDomain} onOpenChange={(v) => showAddDomain = v}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Add Domain</DialogTitle>
			<DialogDescription>
				Add a custom domain to access this application.
			</DialogDescription>
		</DialogHeader>
		<div class="space-y-4 py-2">
			<div class="space-y-2">
				<Label for="domain-host">Host</Label>
				<Input
					id="domain-host"
					placeholder="example.com"
					bind:value={newDomainHost}
				/>
			</div>
			<div class="grid grid-cols-2 gap-4">
				<div class="space-y-2">
					<Label for="domain-port">Port</Label>
					<Input
						id="domain-port"
						type="number"
						placeholder="80"
						bind:value={newDomainPort}
					/>
				</div>
				<div class="space-y-2">
					<Label for="domain-path">Path</Label>
					<Input
						id="domain-path"
						placeholder="/"
						bind:value={newDomainPath}
					/>
				</div>
			</div>
			<div class="flex items-center justify-between">
				<Label for="domain-https">HTTPS</Label>
				<Button
					id="domain-https"
					variant={newDomainHttps ? "default" : "outline"}
					size="sm"
					onclick={() => (newDomainHttps = !newDomainHttps)}
				>
					<Shield class="mr-1 size-3" />
					{newDomainHttps ? "Enabled" : "Disabled"}
				</Button>
			</div>
			<div class="space-y-2">
				<Label>Certificate Type</Label>
				<select
					class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-sm transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
					bind:value={newDomainCertType}
				>
					<option value="none">None</option>
					<option value="letsencrypt">Let's Encrypt</option>
					<option value="custom">Custom</option>
				</select>
			</div>
		</div>
		<DialogFooter>
			<Button variant="outline" onclick={() => (showAddDomain = false)}>Cancel</Button>
			<Button
				onclick={() => addDomainMut.mutate()}
				disabled={addDomainMut.isPending || !newDomainHost.trim()}
			>
				{addDomainMut.isPending ? "Adding..." : "Add Domain"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Delete Domain Confirmation -->
<Dialog open={showDeleteDomain} onOpenChange={(v) => showDeleteDomain = v}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Delete Domain</DialogTitle>
			<DialogDescription>
				Are you sure you want to delete the domain <strong class="font-mono">{domainToDelete?.host}</strong>?
				This will remove the domain routing configuration.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<Button variant="outline" onclick={() => (showDeleteDomain = false)}>Cancel</Button>
			<Button
				variant="destructive"
				onclick={() => domainToDelete && deleteDomainMut.mutate(domainToDelete.id)}
				disabled={deleteDomainMut.isPending}
			>
				{deleteDomainMut.isPending ? "Deleting..." : "Delete Domain"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Add Mount Dialog -->
<Dialog open={showAddMount} onOpenChange={(v) => showAddMount = v}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Add Mount</DialogTitle>
			<DialogDescription>
				Add a volume or bind mount for this application.
			</DialogDescription>
		</DialogHeader>
		<div class="space-y-4 py-2">
			<div class="space-y-2">
				<Label for="mount-host-path">Host Path</Label>
				<Input
					id="mount-host-path"
					placeholder="/var/data/app"
					bind:value={newMountHostPath}
				/>
			</div>
			<div class="space-y-2">
				<Label for="mount-path">Container Path</Label>
				<Input
					id="mount-path"
					placeholder="/app/data"
					bind:value={newMountPath}
				/>
			</div>
			<div class="space-y-2">
				<Label>Mount Type</Label>
				<select
					class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-sm transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
					bind:value={newMountType}
				>
					<option value="bind">Bind</option>
					<option value="volume">Volume</option>
					<option value="tmpfs">Tmpfs</option>
				</select>
			</div>
		</div>
		<DialogFooter>
			<Button variant="outline" onclick={() => (showAddMount = false)}>Cancel</Button>
			<Button
				onclick={() => addMountMut.mutate()}
				disabled={addMountMut.isPending || !newMountHostPath.trim() || !newMountPath.trim()}
			>
				{addMountMut.isPending ? "Adding..." : "Add Mount"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Add Port Dialog -->
<Dialog open={showAddPort} onOpenChange={(v) => showAddPort = v}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Add Port</DialogTitle>
			<DialogDescription>
				Map a container port to a host port.
			</DialogDescription>
		</DialogHeader>
		<div class="space-y-4 py-2">
			<div class="grid grid-cols-2 gap-4">
				<div class="space-y-2">
					<Label for="port-published">Published Port (host)</Label>
					<Input
						id="port-published"
						type="number"
						placeholder="3000"
						bind:value={newPortPublished}
					/>
				</div>
				<div class="space-y-2">
					<Label for="port-target">Target Port (container)</Label>
					<Input
						id="port-target"
						type="number"
						placeholder="80"
						bind:value={newPortTarget}
					/>
				</div>
			</div>
			<div class="space-y-2">
				<Label>Protocol</Label>
				<select
					class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-sm transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
					bind:value={newPortProtocol}
				>
					<option value="tcp">TCP</option>
					<option value="udp">UDP</option>
				</select>
			</div>
		</div>
		<DialogFooter>
			<Button variant="outline" onclick={() => (showAddPort = false)}>Cancel</Button>
			<Button
				onclick={() => addPortMut.mutate()}
				disabled={addPortMut.isPending}
			>
				{addPortMut.isPending ? "Adding..." : "Add Port"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Add Security Rule Dialog -->
<Dialog open={showAddSecurity} onOpenChange={(v) => showAddSecurity = v}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Add Security User</DialogTitle>
			<DialogDescription>
				Add a basic-auth username/password pair for this application.
			</DialogDescription>
		</DialogHeader>
		<div class="space-y-4 py-2">
			<div class="space-y-2">
				<Label for="security-username">Username</Label>
				<Input
					id="security-username"
					placeholder="e.g. admin"
					bind:value={newSecurityUsername}
				/>
			</div>
			<div class="space-y-2">
				<Label for="security-password">Password</Label>
				<Input
					id="security-password"
					type="password"
					placeholder="Basic auth password"
					bind:value={newSecurityPassword}
				/>
			</div>
		</div>
		<DialogFooter>
			<Button variant="outline" onclick={() => (showAddSecurity = false)}>Cancel</Button>
			<Button
				onclick={() => addSecurityMut.mutate()}
				disabled={addSecurityMut.isPending || !newSecurityUsername.trim() || !newSecurityPassword.trim()}
			>
				{addSecurityMut.isPending ? "Adding..." : "Add User"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Create Volume Backup Dialog -->
<Dialog open={showCreateVolumeBackup} onOpenChange={(v) => { if (!v) showCreateVolumeBackup = false; }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Create Volume Backup</DialogTitle>
			<DialogDescription>Configure a scheduled volume backup for this application.</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-4 py-4">
			<div>
				<Label>Task Name</Label>
				<Input placeholder="Daily backup" bind:value={vbName} />
			</div>
			<div>
				<Label>Volume Name</Label>
				<Input placeholder="my-volume" bind:value={vbVolumeName} />
			</div>
			<div>
				<Label>Prefix</Label>
				<Input placeholder="backups/my-volume" bind:value={vbPrefix} />
			</div>
			<div>
				<Label>Destination</Label>
				<select
					class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-sm transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
					bind:value={vbDestinationId}
				>
					<option value="" disabled>Select a backup destination</option>
					{#each destinations as destination (destination.id)}
						<option value={destination.id}>{destination.name}</option>
					{/each}
				</select>
			</div>
			<div>
				<Label>Schedule (cron)</Label>
				<Input placeholder="0 3 * * *" bind:value={vbCron} />
			</div>
		</div>
		<DialogFooter>
			<Button variant="outline" onclick={() => (showCreateVolumeBackup = false)}>Cancel</Button>
			<Button onclick={() => createVolumeBackupMut.mutate()} disabled={createVolumeBackupMut.isPending || !vbName.trim() || !vbVolumeName.trim() || !vbPrefix.trim() || !vbDestinationId || !vbCron.trim()}>
				{createVolumeBackupMut.isPending ? "Creating..." : "Create"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
