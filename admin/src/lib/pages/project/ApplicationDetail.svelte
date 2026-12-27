<script lang="ts">
	import VolumeBackupRuns from "$lib/components/shared/VolumeBackupRuns.svelte";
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
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import SettingsForm from "$lib/components/shared/SettingsForm.svelte";
	import DomainDnsNote from "$lib/components/shared/DomainDnsNote.svelte";
	import EnvVars from "$lib/components/shared/EnvVars.svelte";
	import HealthMonitor from "$lib/components/shared/HealthMonitor.svelte";
	import TrafficTable from "$lib/components/shared/TrafficTable.svelte";
	import { previewDeploymentApi, rollbackApi, volumeBackupApi, type PreviewDeployment, type Rollback, type VolumeBackup } from "$lib/api/client";
	import {
		applicationsApi,
		buildsApi,
		certificatesApi,
		deploymentsApi,
		destinationsApi,
		domainsApi,
		environmentsApi,
		mountsApi,
		portsApi,
		registryApi,
		schedulesApi,
		trafficApi,
		securityApi,
		serversApi,
		type Application,
		type UpdateApplicationRequest,
		type TransferSummary,
		type AppMonitoringSample,
		type Deployment,
		type Domain,
		type Mount,
		type Port,
		type Schedule,
		type SecurityRule,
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

	// `value` is the lowercase form the API returns for a build type
	// (`format!("{:?}")` of the entity enum), which it accepts back as it is.
	const buildTypeOptions = [
		{ label: "Dockerfile", value: "dockerfile" },
		{ label: "Nixpacks", value: "nixpacks" },
		{ label: "Static", value: "static" },
		{ label: "Railpack", value: "railpack" },
		{ label: "Heroku", value: "herokubuildpacks" },
		{ label: "Paketo", value: "paketobuildpacks" },
	] as const;

	const tabClass =
		"inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow";
	const tabContentClass =
		"mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2";

	// Domain form state. A number field holds `null` while its input is empty.
	type NewDomain = {
		host: string;
		port: number | null;
		path: string;
		https: boolean;
		certificate_type: string;
		certificate_id: string;
		forward_auth_enabled: boolean;
	};
	const emptyDomain: NewDomain = {
		host: "",
		port: 80,
		path: "/",
		https: false,
		certificate_type: "none",
		certificate_id: "",
		forward_auth_enabled: false,
	};
	let newDomain = $state<NewDomain>({ ...emptyDomain });
	const certificatesQuery = useQuery(() => certificatesApi.list());
	const newDomainFields = $derived<Field<NewDomain>[]>([
		{ kind: "text", name: "host", label: "Host", required: true, placeholder: "example.com" },
		{ kind: "number", name: "port", label: "Port", min: 1, max: 65535 },
		{ kind: "text", name: "path", label: "Path", placeholder: "/" },
		{ kind: "toggle", name: "https", label: "HTTPS" },
		{
			kind: "select",
			name: "certificate_type",
			label: "Certificate",
			options: [
				{ value: "none", label: "None" },
				{ value: "letsencrypt", label: "Let's Encrypt" },
				{ value: "custom", label: "An uploaded certificate, or a named resolver" },
			],
		},
		{
			kind: "select",
			name: "certificate_id",
			label: "Uploaded certificate",
			options: [
				{ value: "", label: "None named" },
				...(certificatesQuery.data ?? []).map((certificate) => ({ value: certificate.id, label: certificate.name })),
			],
			help: "The certificate served to this domain with the certificate type custom (PRX-023).",
		},
		{
			kind: "toggle",
			name: "forward_auth_enabled",
			label: "Forward auth: the auth service of the server asks every request to sign in",
			help: "The auth service is deployed on the Proxy page; the API refuses the domain while there is none.",
		},
	]);
	// The last domain the form stored, with what the API answered about its DNS.
	let addedDomain = $state<Domain | null>(null);

	// Environment: the variables are one table of their own (`EnvVars.svelte`), which reads them
	// from the API when the page opens, so a change touches the one it names.
	const onEnvWritten = () => appQuery.refetch();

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

	const appQuery = useQuery(() => applicationsApi.get(serviceId));
	const deploymentsQuery = useQuery(() => deploymentsApi.listByApp(serviceId));
	const domainsQuery = useQuery(() => domainsApi.listByApp(serviceId));
	const mountsQuery = useQuery(() => mountsApi.list(serviceId));
	const portsQuery = useQuery(() => portsApi.list(serviceId));
	const securityQuery = useQuery(() => securityApi.list(serviceId));
	const previewQuery = useQuery(() => previewDeploymentApi.listByApp(serviceId));
	const rollbacksQuery = useQuery(() => rollbackApi.listByApp(serviceId));
	// plan task 13 — per-app monitoring samples + linked schedules
	const monitoringQuery = useQuery(() => applicationsApi.monitoring(serviceId), 30_000);
	const trafficQuery = useQuery(() => trafficApi.application(serviceId));
	const allSchedulesQuery = useQuery(() => schedulesApi.list());
	const appSchedules = $derived(
		(allSchedulesQuery.data ?? []).filter((s: Schedule) => s.service_id === serviceId),
	);
	// What the settings forms offer a choice of: servers, registries, builds of this
	// environment, and the environments a clone or a move can go to.
	const serversQuery = useQuery(() => serversApi.list());
	const registriesQuery = useQuery(() => registryApi.list());
	const buildsQuery = useQuery(() => buildsApi.listByEnv(envId));
	const environmentsQuery = useQuery(() => environmentsApi.list(projectId));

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

	const deleteMut = useMutation(
		(_v: void) => applicationsApi.delete(serviceId),
		{
			onSuccess: () => {
				push(`/dashboard/project/${projectId}/environment/${envId}`);
			},
		},
	);

	const saveSecretsMut = useMutation(
		(_v: void) => applicationsApi.update(serviceId, { build_secrets: JSON.stringify(buildSecrets) }),
		{ onSuccess: () => appQuery.refetch() },
	);

	const addDomainMut = useMutation(
		(_v: void) =>
			domainsApi.create({
				host: newDomain.host.trim(),
				port: newDomain.port ?? 80,
				path: newDomain.path.trim() || "/",
				https: newDomain.https,
				certificate_type: newDomain.certificate_type,
				certificate_id: newDomain.certificate_type === "custom" && newDomain.certificate_id ? newDomain.certificate_id : undefined,
				forward_auth_enabled: newDomain.forward_auth_enabled,
				application_id: serviceId,
			}),
		{
			// The form stays open: its answer says how the DNS of the host stands.
			onSuccess: (domain) => {
				addedDomain = domain;
				newDomain = { ...emptyDomain };
				domainsQuery.refetch();
			},
		},
	);

	const toggleDomainMut = useMutation(
		(domainId: string) => domainsApi.toggle(domainId),
		{ onSuccess: () => domainsQuery.refetch() },
	);

	const primaryDomainMut = useMutation(
		(arg: { id: string; primary: boolean }) =>
			arg.primary ? domainsApi.unsetPrimary(arg.id) : domainsApi.setPrimary(arg.id),
		{ onSuccess: () => domainsQuery.refetch() },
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

	const shareMountMut = useMutation(
		(mount: Mount) =>
			mountsApi.update(mount.id, { share_with_previews: !mount.share_with_previews }),
		{ onSuccess: () => mountsQuery.refetch() },
	);

	let previewRef = $state("");

	const createPreviewMut = useMutation(
		(_v: void) =>
			previewDeploymentApi.createFromRef(
				serviceId,
				app?.source_type === "docker" ? { tag: previewRef.trim() } : { branch: previewRef.trim() },
			),
		{
			onSuccess: () => {
				previewRef = "";
				previewQuery.refetch();
				deploymentsQuery.refetch();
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

	// ── Settings sections ──────────────────────────────────────────────
	// Each section is one form over the application: its values are read from the
	// application as the API answers it, and written back with one PATCH. A field
	// carries the name the request gives it, so the reason of a refusal shows under it.

	/** Sends the settings of one section, and answers with the application as it is stored. */
	function saveSettings(body: UpdateApplicationRequest): Promise<Application> {
		return applicationsApi.update(serviceId, body);
	}

	/** A JSON field as a code box shows it: the JSON as it is stored, or the text when the API stored a string. */
	function jsonText(value: unknown): string {
		if (value === null || value === undefined) return "";
		return typeof value === "string" ? value : JSON.stringify(value, null, 2);
	}

	/**
	 * The text of a code box as a field that is not a Swarm one is sent: the JSON it holds, or
	 * else the text, which those fields take in a form of their own (`KEY=VALUE` lines for
	 * labels, a comma-separated list for aliases and device ids). A Swarm field is sent as its
	 * text, which the API reads as JSON.
	 */
	function jsonOrText(text: string): unknown {
		try {
			return JSON.parse(text);
		} catch {
			return text;
		}
	}

	const serverOptions = $derived((serversQuery.data ?? []).map((server) => ({ value: server.id, label: server.name })));
	const registryOptions = $derived(
		(registriesQuery.data ?? []).map((registry) => ({ value: registry.id, label: registry.registry_name })),
	);
	const buildOptions = $derived((buildsQuery.data ?? []).map((build) => ({ value: build.id, label: build.name })));
	const environmentOptions = $derived(
		(environmentsQuery.data ?? []).map((environment) => ({ value: environment.id ?? "", label: environment.name ?? "" })),
	);

	// ── Source ──
	type SourceValues = {
		repo_url: string;
		branch: string;
		git_commit_sha: string;
		git_lfs_enabled: boolean;
		git_shallow_clone_enabled: boolean;
		docker_image: string;
		registry_url: string;
	};

	const sourceFields: Field<SourceValues>[] = [
		{
			kind: "text",
			name: "repo_url",
			label: "Repository",
			placeholder: "https://github.com/owner/repository.git",
			help: "Empty for a Docker source.",
		},
		{ kind: "text", name: "branch", label: "Branch", placeholder: "main" },
		{
			kind: "text",
			name: "git_commit_sha",
			label: "Pinned commit",
			help: "4 to 64 hex digits. Each deploy builds this commit until the pin is cleared.",
		},
		{ kind: "toggle", name: "git_lfs_enabled", label: "Clone Git LFS files" },
		{ kind: "toggle", name: "git_shallow_clone_enabled", label: "Shallow clone" },
		{
			kind: "text",
			name: "docker_image",
			label: "Docker image",
			placeholder: "nginx:alpine",
			help: "The image a Docker source runs, instead of building one.",
		},
		{ kind: "text", name: "registry_url", label: "Registry URL", placeholder: "registry.example.com" },
	];

	function readSource(a: Application): SourceValues {
		return {
			repo_url: a.repo_url ?? "",
			branch: a.branch ?? "",
			git_commit_sha: a.git_commit_sha ?? "",
			git_lfs_enabled: a.git_lfs_enabled,
			git_shallow_clone_enabled: a.git_shallow_clone_enabled,
			docker_image: a.docker_image ?? "",
			registry_url: a.registry_url ?? "",
		};
	}

	function writeSource(v: SourceValues): Promise<Application> {
		return saveSettings({
			repo_url: v.repo_url,
			branch: v.branch,
			git_commit_sha: v.git_commit_sha || null,
			git_lfs_enabled: v.git_lfs_enabled,
			git_shallow_clone_enabled: v.git_shallow_clone_enabled,
			docker_image: v.docker_image,
			registry_url: v.registry_url,
		});
	}

	// ── Builders ──
	type BuilderValues = {
		build_type: string;
		build_server_id: string;
		build_registry_id: string;
		build_id: string;
		heroku_version: string;
		railpack_version: string;
		dockerfile: string;
		docker_context_path: string;
		docker_build_stage: string;
		publish_directory: string;
		is_static_spa: boolean;
	};

	const builderFields = $derived<Field<BuilderValues>[]>([
		{
			kind: "select",
			name: "build_type",
			label: "Build type",
			options: buildTypeOptions.map((bt) => ({ value: bt.value, label: bt.label })),
			help: "How the image is built. A change applies at the next deploy.",
		},
		{
			kind: "select",
			name: "build_server_id",
			label: "Build server",
			options: serverOptions,
			placeholder: "The application's server",
			help: "Where the image is built. Another server than the application's needs a build registry.",
		},
		{
			kind: "select",
			name: "build_registry_id",
			label: "Build registry",
			options: registryOptions,
			placeholder: "None",
			help: "The registry a built image is pushed to, so the application's server can pull it.",
		},
		{
			kind: "select",
			name: "build_id",
			label: "Build followed",
			options: buildOptions,
			placeholder: "None: build from the source",
			help: "A build whose newest version every deploy takes, building nothing.",
		},
		{ kind: "text", name: "heroku_version", label: "Heroku builder version", placeholder: "24", help: "The builder image is heroku/builder:<version>. Empty uses the default." },
		{ kind: "text", name: "railpack_version", label: "Railpack version", placeholder: "1.2.3", help: "Empty uses the default Railpack version." },
		{ kind: "text", name: "dockerfile", label: "Dockerfile path", placeholder: "Dockerfile", help: "Dockerfile path for a Dockerfile build. Empty uses the default." },
		{ kind: "text", name: "docker_context_path", label: "Docker build context", help: "Empty uses the source root as the context." },
		{ kind: "text", name: "docker_build_stage", label: "Docker build stage", help: "Empty builds the final stage." },
		{ kind: "text", name: "publish_directory", label: "Publish directory", help: "For a static build. Empty uses the build output." },
		{ kind: "toggle", name: "is_static_spa", label: "Static SPA" },
	]);

	function readBuilder(a: Application): BuilderValues {
		return {
			build_type: a.build_type ?? "",
			build_server_id: a.build_server_id ?? "",
			build_registry_id: a.build_registry_id ?? "",
			build_id: a.build_id ?? "",
			heroku_version: a.heroku_version ?? "",
			railpack_version: a.railpack_version ?? "",
			dockerfile: a.dockerfile ?? "",
			docker_context_path: a.docker_context_path ?? "",
			docker_build_stage: a.docker_build_stage ?? "",
			publish_directory: a.publish_directory ?? "",
			is_static_spa: a.is_static_spa ?? false,
		};
	}

	function writeBuilder(v: BuilderValues): Promise<Application> {
		return saveSettings({
			build_type: v.build_type,
			build_server_id: v.build_server_id,
			build_registry_id: v.build_registry_id,
			build_id: v.build_id || null,
			heroku_version: v.heroku_version || null,
			railpack_version: v.railpack_version || null,
			dockerfile: v.dockerfile || null,
			docker_context_path: v.docker_context_path || null,
			docker_build_stage: v.docker_build_stage || null,
			publish_directory: v.publish_directory || null,
			is_static_spa: v.is_static_spa,
		});
	}

	// ── Build options ──
	type BuildOptionValues = {
		dockerfile_content: string;
		install_command: string;
		build_command: string;
		start_command: string;
		static_image: string;
		custom_nginx_configuration: string;
		include_source_commit_in_build: boolean;
		inject_build_args_to_dockerfile: boolean;
		is_debug_enabled: boolean;
	};

	const buildOptionFields: Field<BuildOptionValues>[] = [
		{
			kind: "code",
			name: "dockerfile_content",
			label: "Dockerfile",
			placeholder: "FROM node:22",
			help: "An inline Dockerfile is built from a temporary directory, with no Git checkout.",
		},
		{
			kind: "text",
			name: "install_command",
			label: "Install command",
			help: "Replaces the install command Nixpacks or Railpack detected.",
		},
		{
			kind: "text",
			name: "build_command",
			label: "Build command",
			help: "Replaces the build command Nixpacks or Railpack detected.",
		},
		{
			kind: "text",
			name: "start_command",
			label: "Start command",
			help: "Replaces the start command Nixpacks or Railpack detected.",
		},
		{
			kind: "text",
			name: "static_image",
			label: "Static image",
			placeholder: "nginx:alpine",
			help: "The image that serves the files of a static build: nginx, Apache (httpd) or Caddy.",
		},
		{
			kind: "code",
			name: "custom_nginx_configuration",
			label: "nginx configuration",
			help: "For a static build on nginx. A configuration nginx rejects fails the deploy with its output.",
		},
		{ kind: "toggle", name: "include_source_commit_in_build", label: "Include the source commit in the build" },
		{ kind: "toggle", name: "inject_build_args_to_dockerfile", label: "Add the build args to the Dockerfile" },
		{ kind: "toggle", name: "is_debug_enabled", label: "Verbose build output" },
	];

	function readBuildOptions(a: Application): BuildOptionValues {
		return {
			dockerfile_content: a.dockerfile_content ?? "",
			install_command: a.install_command ?? "",
			build_command: a.build_command ?? "",
			start_command: a.start_command ?? "",
			static_image: a.static_image ?? "",
			custom_nginx_configuration: a.custom_nginx_configuration ?? "",
			include_source_commit_in_build: a.include_source_commit_in_build,
			inject_build_args_to_dockerfile: a.inject_build_args_to_dockerfile,
			is_debug_enabled: a.is_debug_enabled,
		};
	}

	function writeBuildOptions(v: BuildOptionValues): Promise<Application> {
		return saveSettings({
			dockerfile_content: v.dockerfile_content || null,
			install_command: v.install_command || null,
			build_command: v.build_command || null,
			start_command: v.start_command || null,
			static_image: v.static_image || null,
			custom_nginx_configuration: v.custom_nginx_configuration || null,
			include_source_commit_in_build: v.include_source_commit_in_build,
			inject_build_args_to_dockerfile: v.inject_build_args_to_dockerfile,
			is_debug_enabled: v.is_debug_enabled,
		});
	}

	// ── Limits ──
	type LimitValues = {
		cpu_limit: string;
		cpu_reservation: string;
		memory_limit: string;
		memory_reservation: string;
		limits_memory_swap: string;
		limits_memory_swappiness: number | null;
		limits_cpuset: string;
		limits_cpu_shares: number | null;
	};

	const limitFields: Field<LimitValues>[] = [
		{
			kind: "text",
			name: "cpu_limit",
			label: "CPU limit (cores)",
			placeholder: "0.5",
			help: "Cores as a decimal, such as 0.5 or 2. Empty is no limit.",
		},
		{
			kind: "text",
			name: "cpu_reservation",
			label: "CPU reservation (cores)",
			placeholder: "0.25",
			help: "Cores reserved for the container. Empty is none.",
		},
		{
			kind: "text",
			name: "memory_limit",
			label: "Memory limit (MB)",
			placeholder: "512",
			help: "Megabytes, or a number with b, k, m, g or t, such as 512m. Empty is no limit.",
		},
		{
			kind: "text",
			name: "memory_reservation",
			label: "Memory reservation (MB)",
			placeholder: "256",
			help: "Megabytes Docker tries to keep free for the container. Empty is none.",
		},
		{
			kind: "text",
			name: "limits_memory_swap",
			label: "Memory and swap",
			placeholder: "1g",
			help: "A number with a unit; -1 is unlimited. Empty is none. Not on Docker Swarm.",
		},
		{
			kind: "number",
			name: "limits_memory_swappiness",
			label: "Memory swappiness",
			min: 0,
			max: 100,
			help: "0 to 100. Empty is Docker's default. Not on Docker Swarm.",
		},
		{
			kind: "text",
			name: "limits_cpuset",
			label: "CPU set",
			placeholder: "0-2,7",
			help: "The CPUs the container may run on. Empty is all of them. Not on Docker Swarm.",
		},
		{
			kind: "number",
			name: "limits_cpu_shares",
			label: "CPU shares",
			min: 2,
			max: 262144,
			help: "Its weight against other containers. Empty is Docker's default. Not on Docker Swarm.",
		},
	];

	function readLimits(a: Application): LimitValues {
		return {
			cpu_limit: a.cpu_limit ?? "",
			cpu_reservation: a.cpu_reservation ?? "",
			memory_limit: a.memory_limit ?? "",
			memory_reservation: a.memory_reservation ?? "",
			limits_memory_swap: a.limits_memory_swap ?? "",
			limits_memory_swappiness: a.limits_memory_swappiness ?? null,
			limits_cpuset: a.limits_cpuset ?? "",
			limits_cpu_shares: a.limits_cpu_shares ?? null,
		};
	}

	// A blank string clears a limit on the API: `null` would leave the stored value as it is.
	function writeLimits(v: LimitValues): Promise<Application> {
		return saveSettings({
			cpu_limit: v.cpu_limit,
			cpu_reservation: v.cpu_reservation,
			memory_limit: v.memory_limit,
			memory_reservation: v.memory_reservation,
			limits_memory_swap: v.limits_memory_swap,
			limits_memory_swappiness: v.limits_memory_swappiness,
			limits_cpuset: v.limits_cpuset,
			limits_cpu_shares: v.limits_cpu_shares,
		});
	}

	// ── Container options ──
	type ContainerOptionValues = {
		custom_docker_run_options: string;
		custom_labels: string;
		custom_network_aliases: string;
		container_runtime: string;
		is_consistent_container_name_enabled: boolean;
		custom_container_name: string;
	};

	const containerOptionFields: Field<ContainerOptionValues>[] = [
		{
			kind: "code",
			name: "custom_docker_run_options",
			label: "Docker run options",
			placeholder: "--add-host=api.example.com=10.0.0.1",
			help: "Only options on the allow-list are accepted. --privileged needs the instance setting that allows it.",
		},
		{
			kind: "code",
			name: "custom_labels",
			label: "Custom labels",
			placeholder: '{"team": "payments"}',
			help: "A JSON object, or KEY=VALUE lines. com.oxploy.* is reserved.",
		},
		{
			kind: "code",
			name: "custom_network_aliases",
			label: "Network aliases",
			placeholder: '["api", "payments-api"]',
			help: "Other names the application answers to on its network: a JSON array, or a comma-separated list.",
		},
		{
			kind: "text",
			name: "container_runtime",
			label: "Container runtime",
			placeholder: "sysbox",
			help: "A runtime installed on the server, such as sysbox for systemd in a container.",
		},
		{
			kind: "toggle",
			name: "is_consistent_container_name_enabled",
			label: "Keep one container name",
			help: "The container keeps the same name after every deploy. Not on Docker Swarm.",
		},
		{ kind: "text", name: "custom_container_name", label: "Container name", placeholder: "my-app" },
	];

	function readContainerOptions(a: Application): ContainerOptionValues {
		return {
			custom_docker_run_options: a.custom_docker_run_options ?? "",
			custom_labels: jsonText(a.custom_labels),
			custom_network_aliases: jsonText(a.custom_network_aliases),
			container_runtime: a.container_runtime ?? "",
			is_consistent_container_name_enabled: a.is_consistent_container_name_enabled,
			custom_container_name: a.custom_container_name ?? "",
		};
	}

	function writeContainerOptions(v: ContainerOptionValues): Promise<Application> {
		return saveSettings({
			custom_docker_run_options: v.custom_docker_run_options,
			custom_labels: jsonOrText(v.custom_labels),
			custom_network_aliases: jsonOrText(v.custom_network_aliases),
			container_runtime: v.container_runtime || null,
			is_consistent_container_name_enabled: v.is_consistent_container_name_enabled,
			custom_container_name: v.custom_container_name || null,
		});
	}

	// ── GPU ──
	type GpuValues = {
		gpu_enabled: boolean;
		gpu_driver: string;
		gpu_count: string;
		gpu_device_ids: string;
		gpu_options: string;
	};

	const gpuFields: Field<GpuValues>[] = [
		{ kind: "toggle", name: "gpu_enabled", label: "Give the container GPU access" },
		{
			kind: "text",
			name: "gpu_driver",
			label: "GPU driver",
			placeholder: "nvidia",
			help: "Docker Swarm takes nvidia alone.",
		},
		{
			kind: "text",
			name: "gpu_count",
			label: "Number of GPUs",
			placeholder: "1",
			help: "A number. Docker Swarm takes no all.",
		},
		{
			kind: "code",
			name: "gpu_device_ids",
			label: "GPU device IDs",
			placeholder: '["GPU-0e1f8ad5"]',
			help: "A JSON array, or a comma-separated list.",
		},
		{
			kind: "code",
			name: "gpu_options",
			label: "GPU options",
			placeholder: "key=value, key=value",
			help: "Not on Docker Swarm.",
		},
	];

	function readGpu(a: Application): GpuValues {
		return {
			gpu_enabled: a.gpu_enabled,
			gpu_driver: a.gpu_driver ?? "",
			gpu_count: a.gpu_count ?? "",
			gpu_device_ids: jsonText(a.gpu_device_ids),
			gpu_options: a.gpu_options ?? "",
		};
	}

	function writeGpu(v: GpuValues): Promise<Application> {
		return saveSettings({
			gpu_enabled: v.gpu_enabled,
			gpu_driver: v.gpu_driver || null,
			gpu_count: v.gpu_count || null,
			gpu_device_ids: jsonOrText(v.gpu_device_ids),
			gpu_options: v.gpu_options || null,
		});
	}

	// ── Health check ──
	type HealthCheckValues = {
		health_check_enabled: boolean;
		health_check_type: string;
		health_check_command: string;
		health_check_method: string;
		health_check_scheme: string;
		health_check_host: string;
		health_check_port: number | null;
		health_check_path: string;
		health_check_return_code: number | null;
		health_check_response_text: string;
		health_check_interval: number | null;
		health_check_timeout: number | null;
		health_check_retries: number | null;
		health_check_start_period: number | null;
	};

	const healthCheckFields: Field<HealthCheckValues>[] = [
		{ kind: "toggle", name: "health_check_enabled", label: "Enable the container health check" },
		{
			kind: "select",
			name: "health_check_type",
			label: "Type",
			options: [
				{ value: "http", label: "HTTP request" },
				{ value: "cmd", label: "Command" },
			],
		},
		{ kind: "text", name: "health_check_path", label: "Path", placeholder: "/health" },
		{
			kind: "select",
			name: "health_check_method",
			label: "Method",
			options: ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"].map((method) => ({
				value: method,
				label: method,
			})),
		},
		{
			kind: "select",
			name: "health_check_scheme",
			label: "Scheme",
			options: [
				{ value: "http", label: "HTTP" },
				{ value: "https", label: "HTTPS" },
			],
		},
		{ kind: "text", name: "health_check_host", label: "Host", placeholder: "localhost" },
		{
			kind: "number",
			name: "health_check_port",
			label: "Port",
			min: 1,
			max: 65535,
			help: "Empty clears the port.",
		},
		{
			kind: "number",
			name: "health_check_return_code",
			label: "Status code that means healthy",
			min: 100,
			max: 599,
			placeholder: "200",
		},
		{
			kind: "text",
			name: "health_check_response_text",
			label: "Text the response must contain",
			placeholder: "ok",
		},
		{
			kind: "code",
			name: "health_check_command",
			label: "Command",
			placeholder: "curl -f http://localhost/health",
			help: "For a command check: it exits 0 while the application is healthy.",
		},
		{ kind: "number", name: "health_check_interval", label: "Interval (seconds)", min: 1, max: 3600 },
		{ kind: "number", name: "health_check_timeout", label: "Timeout (seconds)", min: 1, max: 3600 },
		{ kind: "number", name: "health_check_retries", label: "Retries", min: 1, max: 100 },
		{ kind: "number", name: "health_check_start_period", label: "Start period (seconds)", min: 0, max: 3600 },
	];

	function readHealthCheck(a: Application): HealthCheckValues {
		return {
			health_check_enabled: a.health_check_enabled,
			health_check_type: a.health_check_type ?? "http",
			health_check_command: a.health_check_command ?? "",
			health_check_method: a.health_check_method ?? "GET",
			health_check_scheme: a.health_check_scheme ?? "http",
			health_check_host: a.health_check_host ?? "",
			health_check_port: a.health_check_port ?? null,
			health_check_path: a.health_check_path ?? "/",
			health_check_return_code: a.health_check_return_code ?? null,
			health_check_response_text: a.health_check_response_text ?? "",
			health_check_interval: a.health_check_interval ?? null,
			health_check_timeout: a.health_check_timeout ?? null,
			health_check_retries: a.health_check_retries ?? null,
			health_check_start_period: a.health_check_start_period ?? null,
		};
	}

	// A number the API takes as `Option` keeps its stored value when the request names none, so
	// an empty code or timing changes nothing. The port is clearable: null clears it (P17.S16).
	function kept(value: number | null): number | undefined {
		return value === null ? undefined : value;
	}

	function writeHealthCheck(v: HealthCheckValues): Promise<Application> {
		return saveSettings({
			health_check_enabled: v.health_check_enabled,
			health_check_type: v.health_check_type,
			health_check_command: v.health_check_command,
			health_check_method: v.health_check_method,
			health_check_scheme: v.health_check_scheme,
			health_check_host: v.health_check_host,
			health_check_path: v.health_check_path,
			health_check_response_text: v.health_check_response_text,
			health_check_port: v.health_check_port,
			health_check_return_code: kept(v.health_check_return_code),
			health_check_interval: kept(v.health_check_interval),
			health_check_timeout: kept(v.health_check_timeout),
			health_check_retries: kept(v.health_check_retries),
			health_check_start_period: kept(v.health_check_start_period),
		});
	}

	// ── Swarm ──
	type SwarmValues = {
		replicas: number | null;
		stop_grace_period_swarm: number | null;
		restart_policy_swarm: string;
		placement_swarm: string;
		mode_swarm: string;
		labels_swarm: string;
		network_swarm: string;
		update_config_swarm: string;
		rollback_config_swarm: string;
		health_check_swarm: string;
		ulimits_swarm: string;
		endpoint_spec_swarm: string;
	};

	const swarmJsonHelp = "JSON, with durations in nanoseconds. Empty clears the setting.";

	const swarmFields: Field<SwarmValues>[] = [
		{
			kind: "number",
			name: "replicas",
			label: "Replicas",
			min: 0,
			help: "How many tasks run. 0 stops the service.",
		},
		{
			kind: "number",
			name: "stop_grace_period_swarm",
			label: "Stop grace period (nanoseconds)",
			min: 0,
			help: "How long a task is given to exit before it is killed. Empty clears it.",
		},
		{
			kind: "code",
			name: "restart_policy_swarm",
			label: "Restart policy",
			placeholder: '{"Condition": "on-failure", "Delay": 5000000000, "MaxAttempts": 3}',
			help: swarmJsonHelp,
		},
		{
			kind: "code",
			name: "placement_swarm",
			label: "Placement",
			placeholder: '{"Constraints": ["node.role == worker"], "MaxReplicas": 1}',
			help: swarmJsonHelp,
		},
		{
			kind: "code",
			name: "mode_swarm",
			label: "Mode",
			placeholder: '{"replicated": {"Replicas": 2}}',
			help: swarmJsonHelp,
		},
		{
			kind: "code",
			name: "labels_swarm",
			label: "Service labels",
			placeholder: '{"team": "payments"}',
			help: swarmJsonHelp,
		},
		{
			kind: "code",
			name: "network_swarm",
			label: "Networks",
			placeholder: '[{"Target": "backend", "Aliases": ["api"]}]',
			help: swarmJsonHelp,
		},
		{
			kind: "code",
			name: "update_config_swarm",
			label: "Update config",
			placeholder: '{"Parallelism": 1, "FailureAction": "pause"}',
			help: swarmJsonHelp,
		},
		{
			kind: "code",
			name: "rollback_config_swarm",
			label: "Rollback config",
			placeholder: '{"Parallelism": 1, "FailureAction": "pause"}',
			help: swarmJsonHelp,
		},
		{
			kind: "code",
			name: "health_check_swarm",
			label: "Health check",
			placeholder: '{"Test": ["CMD-SHELL", "curl -f http://localhost/"], "Interval": 10000000000, "Timeout": 5000000000, "Retries": 3}',
			help: swarmJsonHelp,
		},
		{
			kind: "code",
			name: "ulimits_swarm",
			label: "Ulimits",
			placeholder: '[{"Name": "nofile", "Soft": 1024, "Hard": 2048}]',
			help: swarmJsonHelp,
		},
		{
			kind: "code",
			name: "endpoint_spec_swarm",
			label: "Endpoint spec",
			placeholder: '{"Mode": "vip"}',
			help: swarmJsonHelp,
		},
	];

	function readSwarm(a: Application): SwarmValues {
		return {
			replicas: a.replicas ?? null,
			stop_grace_period_swarm: a.stop_grace_period_swarm ?? null,
			restart_policy_swarm: jsonText(a.restart_policy_swarm),
			placement_swarm: jsonText(a.placement_swarm),
			mode_swarm: jsonText(a.mode_swarm),
			labels_swarm: jsonText(a.labels_swarm),
			network_swarm: jsonText(a.network_swarm),
			update_config_swarm: jsonText(a.update_config_swarm),
			rollback_config_swarm: jsonText(a.rollback_config_swarm),
			health_check_swarm: jsonText(a.health_check_swarm),
			ulimits_swarm: jsonText(a.ulimits_swarm),
			endpoint_spec_swarm: jsonText(a.endpoint_spec_swarm),
		};
	}

	// A Swarm JSON field goes as the text of its box: the API reads it as JSON, and refuses it
	// under its own name when it is malformed or breaks the service schema.
	function writeSwarm(v: SwarmValues): Promise<Application> {
		return saveSettings({
			replicas: v.replicas ?? undefined,
			stop_grace_period_swarm: v.stop_grace_period_swarm,
			restart_policy_swarm: v.restart_policy_swarm,
			placement_swarm: v.placement_swarm,
			mode_swarm: v.mode_swarm,
			labels_swarm: v.labels_swarm,
			network_swarm: v.network_swarm,
			update_config_swarm: v.update_config_swarm,
			rollback_config_swarm: v.rollback_config_swarm,
			health_check_swarm: v.health_check_swarm,
			ulimits_swarm: v.ulimits_swarm,
			endpoint_spec_swarm: v.endpoint_spec_swarm,
		});
	}

	// ── Hooks ──
	type HookValues = {
		pre_deploy_command: string;
		pre_deploy_container: string;
		post_deploy_command: string;
		post_deploy_container: string;
	};

	const containerHelp =
		"A running container of the application, by its name or the start of it. Empty picks the application's own.";

	const hookFields: Field<HookValues>[] = [
		{
			kind: "text",
			name: "pre_deploy_command",
			label: "Pre-deploy command",
			placeholder: "php artisan migrate --force",
			help: "Runs before the new version starts. A failure stops the deploy.",
		},
		{ kind: "text", name: "pre_deploy_container", label: "Pre-deploy container", help: containerHelp },
		{
			kind: "text",
			name: "post_deploy_command",
			label: "Post-deploy command",
			help: "Runs once the new version is up. A failure marks the deploy failed and leaves the new version live.",
		},
		{ kind: "text", name: "post_deploy_container", label: "Post-deploy container", help: containerHelp },
	];

	function readHooks(a: Application): HookValues {
		return {
			pre_deploy_command: a.pre_deploy_command ?? "",
			pre_deploy_container: a.pre_deploy_container ?? "",
			post_deploy_command: a.post_deploy_command ?? "",
			post_deploy_container: a.post_deploy_container ?? "",
		};
	}

	function writeHooks(v: HookValues): Promise<Application> {
		return saveSettings(v);
	}

	// ── Previews ──
	type PreviewValues = {
		is_preview_deployments_active: boolean;
		preview_limit: number | null;
		preview_require_collaborator_permissions: boolean;
		is_pr_deployments_public_enabled: boolean;
		preview_url_template: string;
	};

	const previewFields: Field<PreviewValues>[] = [
		{ kind: "toggle", name: "is_preview_deployments_active", label: "Deploy pull requests as previews" },
		{
			kind: "number",
			name: "preview_limit",
			label: "Previews to keep",
			min: 0,
			help: "How many previews the application keeps. Empty is no limit; 0 keeps none.",
		},
		{
			kind: "toggle",
			name: "preview_require_collaborator_permissions",
			label: "Build a fork's pull request for collaborators of the repository alone",
		},
		{ kind: "toggle", name: "is_pr_deployments_public_enabled", label: "Build pull requests from anyone's fork" },
		{
			kind: "text",
			name: "preview_url_template",
			label: "URL template",
			placeholder: "{{pr_id}}.{{domain}}",
			help: "The address of a preview, with {{pr_id}} and {{domain}}. Empty is the default template.",
		},
	];

	function readPreview(a: Application): PreviewValues {
		return {
			is_preview_deployments_active: a.preview.enabled,
			preview_limit: a.preview.limit ?? null,
			preview_require_collaborator_permissions: a.preview.require_collaborator_permissions,
			is_pr_deployments_public_enabled: a.preview.public_pull_requests,
			preview_url_template: a.preview.url_template,
		};
	}

	function writePreview(v: PreviewValues): Promise<Application> {
		return saveSettings({ ...v, preview_url_template: v.preview_url_template || null });
	}

	const redeployPreviewMut = useMutation(
		(previewId: string) => previewDeploymentApi.redeploy(serviceId, previewId),
		{
			onSuccess: () => {
				previewQuery.refetch();
				deploymentsQuery.refetch();
			},
		},
	);

	// ── Rollback ──
	type RollbackValues = {
		rollback_active: boolean;
		rollback_registry_id: string;
	};

	const rollbackFields = $derived<Field<RollbackValues>[]>([
		{
			kind: "toggle",
			name: "rollback_active",
			label: "Keep a rollback snapshot of every deploy",
			help: "Each successful deploy records its image and its configuration, so the list below can restore it with no rebuild.",
		},
		{
			kind: "select",
			name: "rollback_registry_id",
			label: "Rollback registry",
			options: registryOptions,
			placeholder: "None",
			help: "Where the snapshot images are pushed, so a pruning run cannot remove them.",
		},
	]);

	function readRollback(a: Application): RollbackValues {
		return { rollback_active: a.rollback_active, rollback_registry_id: a.rollback_registry_id ?? "" };
	}

	function writeRollback(v: RollbackValues): Promise<Application> {
		return saveSettings({ rollback_active: v.rollback_active, rollback_registry_id: v.rollback_registry_id || null });
	}

	// ── Clone and move ──
	type CloneValues = {
		name: string;
		app_name: string;
		target_environment_id: string;
		target_server_id: string;
		copy_volume_data: boolean;
	};

	let cloneValues = $state<CloneValues>({
		name: "",
		app_name: "",
		target_environment_id: "",
		target_server_id: "",
		copy_volume_data: false,
	});

	const cloneFields = $derived<Field<CloneValues>[]>([
		{ kind: "text", name: "name", label: "Name", placeholder: `${app?.name ?? ""} (copy)` },
		{ kind: "text", name: "app_name", label: "App name", placeholder: "Derived from the original" },
		{ kind: "select", name: "target_environment_id", label: "Environment", options: environmentOptions, placeholder: "Same as the original" },
		{ kind: "select", name: "target_server_id", label: "Server", options: serverOptions, placeholder: "Same as the original" },
		{
			kind: "toggle",
			name: "copy_volume_data",
			label: "Copy volume data",
			help: "Streams the volumes to the copy in a background job.",
		},
	]);

	// An empty field is left out of the request, which then keeps the original's value: an
	// empty server would select the local host.
	const cloneMut = useMutation(
		(v: CloneValues) =>
			applicationsApi.clone(serviceId, {
				...(v.name.trim() ? { name: v.name.trim() } : {}),
				...(v.app_name.trim() ? { app_name: v.app_name.trim() } : {}),
				...(v.target_environment_id ? { target_environment_id: v.target_environment_id } : {}),
				...(v.target_server_id ? { target_server_id: v.target_server_id } : {}),
				copy_volume_data: v.copy_volume_data,
			}),
		{
			onSuccess: (copy) =>
				push(`/dashboard/project/${projectId}/environment/${copy.environment_id}/application/${copy.id}`),
		},
	);

	type MoveValues = { target_environment_id: string };

	let moveValues = $state<MoveValues>({ target_environment_id: "" });

	const moveFields = $derived<Field<MoveValues>[]>([
		{
			kind: "select",
			name: "target_environment_id",
			label: "Environment",
			options: environmentOptions.filter((environment) => environment.value !== envId),
			placeholder: "Choose an environment",
			required: true,
		},
	]);

	const moveMut = useMutation(
		(v: MoveValues) => applicationsApi.move(serviceId, v.target_environment_id),
		{
			onSuccess: (moved) =>
				push(`/dashboard/project/${projectId}/environment/${moved.environment_id}/application/${moved.id}`),
		},
	);

	type MoveServerValues = {
		target_server_id: string;
		copy_volume_data: boolean;
		remove_source_data: boolean;
	};

	let moveServerValues = $state<MoveServerValues>({
		target_server_id: "",
		copy_volume_data: true,
		remove_source_data: false,
	});

	const moveServerFields = $derived<Field<MoveServerValues>[]>([
		{
			kind: "select",
			name: "target_server_id",
			label: "Server",
			options: [{ value: "local", label: "The server Oxploy runs on" }, ...serverOptions],
			placeholder: "Choose a server",
			required: true,
		},
		{
			kind: "toggle",
			name: "copy_volume_data",
			label: "Copy volumes and bind mounts",
			help: "Streams them to the target over SSH before the switch.",
		},
		{
			kind: "toggle",
			name: "remove_source_data",
			label: "Delete the volumes on the source server after the check",
			help: "Removes the named volumes of the source once the copy is verified. Off keeps them.",
		},
	]);

	let lastTransfer = $state<TransferSummary | null>(null);

	const moveServerMut = useMutation(
		(v: MoveServerValues) =>
			applicationsApi.moveServer(serviceId, {
				target_server_id: v.target_server_id,
				copy_volume_data: v.copy_volume_data,
				remove_source_data: v.remove_source_data,
			}),
		{
			onSuccess: (transfer) => {
				lastTransfer = transfer;
				appQuery.refetch();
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

	function deploymentStatusColor(status: string | null | undefined): string {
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
	let runsOf = $state<VolumeBackup | null>(null);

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
			<TabsPrimitive.Trigger value="general" class={tabClass}>General</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="source" class={tabClass}>Source</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="build" class={tabClass}>Build</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="domains" class={tabClass}>Domains</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="environment" class={tabClass}>Environment</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="secrets" class={tabClass}>Secrets</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="mounts" class={tabClass}>Mounts</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="ports" class={tabClass}>Ports</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="security" class={tabClass}>Security</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="resources" class={tabClass}>Resources</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="health-check" class={tabClass}>Health Check</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="health-monitor" class={tabClass}>Health Monitor</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="swarm" class={tabClass}>Swarm</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="hooks" class={tabClass}>Hooks</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="deployments" class={tabClass}>Deployments</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="preview" class={tabClass}>Preview</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="rollbacks" class={tabClass}>Rollbacks</TabsPrimitive.Trigger>
				<TabsPrimitive.Trigger value="volume-backups" class={tabClass}>Vol. Backups</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="monitoring" class={tabClass}>Monitoring</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="schedules" class={tabClass}>Schedules</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="logs" class={tabClass}>Logs</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="terminal" class={tabClass}>Terminal</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="advanced" class={tabClass}>Advanced</TabsPrimitive.Trigger>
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
							<Badge variant="secondary">{buildTypeOptions.find((o) => o.value === app?.build_type)?.label ?? app?.build_type ?? "-"}</Badge>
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


		<!-- Source Tab -->
		<TabsPrimitive.Content value="source" class={tabContentClass}>
			<Card>
				<CardHeader>
					<CardTitle class="text-base">Source</CardTitle>
					<CardDescription class="text-sm text-muted-foreground">
						What a deploy pulls. The source type is {app?.source_type || "unknown"}; an account of a Git provider is picked on the General tab.
					</CardDescription>
				</CardHeader>
				<CardContent>
					<SettingsForm
						fields={sourceFields}
						resource={app}
						read={readSource}
						write={writeSource}
						submitLabel="Save Source"
					/>
				</CardContent>
			</Card>
		</TabsPrimitive.Content>

		<!-- Build Tab -->
		<TabsPrimitive.Content value="build" class={tabContentClass}>
			<div class="flex flex-col gap-6">
				<Card>
					<CardHeader>
						<CardTitle class="text-base">Builder</CardTitle>
						<CardDescription class="text-sm text-muted-foreground">How, where and from what the image is built.</CardDescription>
						<MaturityLabel feature="builds" />
					</CardHeader>
					<CardContent>
						<SettingsForm
							fields={builderFields}
							resource={app}
							read={readBuilder}
							write={writeBuilder}
							submitLabel="Save Builder"
						/>
					</CardContent>
				</Card>

				<Card>
					<CardHeader>
						<CardTitle class="text-base">Build Options</CardTitle>
					</CardHeader>
					<CardContent>
						<SettingsForm
							fields={buildOptionFields}
							resource={app}
							read={readBuildOptions}
							write={writeBuildOptions}
							submitLabel="Save Build Options"
						/>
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
						onclick={() => {
							addedDomain = null;
							showAddDomain = true;
						}}
					>
						<Plus class="mr-1 size-3" />
						Add Domain
					</Button>
				</CardHeader>
				<CardContent class="flex flex-col gap-3">
					<DomainDnsNote domain={addedDomain} />
					{#if toggleDomainMut.error}<p role="alert" class="text-sm text-destructive">{toggleDomainMut.error}</p>{/if}
					{#if primaryDomainMut.error}<p role="alert" class="text-sm text-destructive">{primaryDomainMut.error}</p>{/if}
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
												{#if domain.is_primary}<Badge>Primary</Badge>{/if}
												{#if !domain.enabled}<Badge variant="destructive">Off</Badge>{/if}
											</div>
										</div>
									</div>
									<div class="flex items-center gap-1">
										<Button variant="outline" size="sm" disabled={toggleDomainMut.isPending} onclick={() => toggleDomainMut.mutate(domain.id)}>{domain.enabled ? "Switch off" : "Switch on"}</Button>
										<Button variant="outline" size="sm" disabled={primaryDomainMut.isPending} onclick={() => primaryDomainMut.mutate({ id: domain.id, primary: domain.is_primary })}>{domain.is_primary ? "Unset primary" : "Make primary"}</Button>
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
				<CardHeader>
					<CardTitle class="text-base">Environment Variables</CardTitle>
				</CardHeader>
				<CardContent>
					<EnvVars scope="applications" id={serviceId} onwritten={onEnvWritten} />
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
												{#if mount.mount_type !== "bind"}
													<label class="flex items-center gap-1 text-xs text-muted-foreground">
														<input
															type="checkbox"
															checked={mount.share_with_previews}
															disabled={shareMountMut.isPending}
															onchange={() => shareMountMut.mutate(mount)}
														/>
														Share with production in previews
													</label>
												{/if}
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
			<TabsPrimitive.Content value="resources" class={tabContentClass}>
				<div class="flex flex-col gap-6">
				<div class="rounded-md border border-blue-200 bg-blue-50 p-3 text-sm text-blue-800">
					Redeploy the application for a change here to take effect.
				</div>

				<Card>
					<CardHeader>
						<CardTitle class="text-base">Limits</CardTitle>
						<MaturityLabel feature="resource-limits" />
					</CardHeader>
					<CardContent>
						<SettingsForm
							fields={limitFields}
							resource={app}
							read={readLimits}
							write={writeLimits}
							submitLabel="Save Limits"
						/>
					</CardContent>
				</Card>

				<Card>
					<CardHeader>
						<CardTitle class="text-base">Container Options</CardTitle>
					</CardHeader>
					<CardContent>
						<SettingsForm
							fields={containerOptionFields}
							resource={app}
							read={readContainerOptions}
							write={writeContainerOptions}
							submitLabel="Save Container Options"
						/>
					</CardContent>
				</Card>

				<Card>
					<CardHeader>
						<CardTitle class="text-base">GPU</CardTitle>
					</CardHeader>
					<CardContent>
						<SettingsForm
							fields={gpuFields}
							resource={app}
							read={readGpu}
							write={writeGpu}
							submitLabel="Save GPU"
						/>
					</CardContent>
				</Card>
				</div>
			</TabsPrimitive.Content>

		<!-- Health Check Tab -->
		<TabsPrimitive.Content value="health-check" class={tabContentClass}>
			<Card>
				<CardHeader>
					<CardTitle class="text-base">Health Check</CardTitle>
					<CardDescription class="text-sm text-muted-foreground">
						How the container is probed: over HTTP, or with a command.
					</CardDescription>
				</CardHeader>
				<CardContent>
					<SettingsForm
						fields={healthCheckFields}
						resource={app}
						read={readHealthCheck}
						write={writeHealthCheck}
						submitLabel="Save Health Check"
					/>
				</CardContent>
			</Card>
		</TabsPrimitive.Content>

		<!-- Swarm Tab -->
		<TabsPrimitive.Content value="swarm" class={tabContentClass}>
			<Card>
				<CardHeader>
					<CardTitle class="text-base">Swarm Settings</CardTitle>
					<CardDescription class="text-sm text-muted-foreground">
						For an application on a Docker Swarm server. The API checks each JSON field against the service it describes.
					</CardDescription>
				</CardHeader>
				<CardContent>
					<SettingsForm
						fields={swarmFields}
						resource={app}
						read={readSwarm}
						write={writeSwarm}
						submitLabel="Save Swarm Settings"
					/>
				</CardContent>
			</Card>
		</TabsPrimitive.Content>

		<!-- Hooks Tab -->
		<TabsPrimitive.Content value="hooks" class={tabContentClass}>
			<Card>
				<CardHeader>
					<CardTitle class="text-base">Deploy Commands</CardTitle>
				</CardHeader>
				<CardContent>
					<SettingsForm
						fields={hookFields}
						resource={app}
						read={readHooks}
						write={writeHooks}
						submitLabel="Save Commands"
					/>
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
		<TabsPrimitive.Content value="preview" class={tabContentClass}>
			<div class="flex flex-col gap-6">
				<Card>
					<CardHeader>
						<CardTitle class="text-base">Preview Settings</CardTitle>
						<MaturityLabel feature="preview-deployments" />
					</CardHeader>
					<CardContent>
						<SettingsForm
							fields={previewFields}
							resource={app}
							read={readPreview}
							write={writePreview}
							submitLabel="Save Preview Settings"
						/>
					</CardContent>
				</Card>

				<Card>
					<CardHeader>
						<CardTitle class="text-base">Preview Deployments</CardTitle>
					</CardHeader>
					<CardContent>
						<form
							class="mb-4 flex items-center gap-2"
							onsubmit={(event) => {
								event.preventDefault();
								if (previewRef.trim()) createPreviewMut.mutate();
							}}
						>
							<Input
								bind:value={previewRef}
								aria-label={app?.source_type === "docker" ? "Image tag" : "Branch"}
								placeholder={app?.source_type === "docker" ? "Image tag" : "Branch"}
							/>
							<Button type="submit" size="sm" disabled={!previewRef.trim() || createPreviewMut.isPending}>
								Create preview
							</Button>
						</form>
						{#if createPreviewMut.isError}
							<p role="alert" class="mb-3 text-sm text-destructive">{createPreviewMut.error}</p>
						{/if}
						{#if previews.length === 0}
							<p class="text-sm text-muted-foreground text-center py-8">
								No preview deployments. They are created from pull requests, or above.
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
												{:else if preview.pull_request_number}
													PR #{preview.pull_request_number}: {preview.pull_request_title}
												{:else}
													{preview.pull_request_title}
												{/if}
											</p>
											<p class="text-xs text-muted-foreground">
												{preview.docker_tag ? `Tag: ${preview.docker_tag}` : `Branch: ${preview.branch}`} · {formatDate(preview.created_at)}
											</p>
										</div>
										<div class="flex items-center gap-2">
											<Badge variant="secondary">{preview.status}</Badge>
											<Button
												variant="outline"
												size="sm"
												onclick={() => redeployPreviewMut.mutate(preview.id)}
												disabled={redeployPreviewMut.isPending}
											>
												<RefreshCw class="mr-1 size-3" />
												Redeploy
											</Button>
											<Button variant="ghost" size="sm" onclick={() => deletePreviewMut.mutate(preview.id)}>
												<Trash2 class="size-4" />
											</Button>
										</div>
									</div>
								{/each}
							</div>
						{/if}
						{#if redeployPreviewMut.isError}
							<p role="alert" class="mt-3 text-sm text-destructive">{redeployPreviewMut.error}</p>
						{/if}
					</CardContent>
				</Card>
			</div>
		</TabsPrimitive.Content>

		<!-- Rollbacks Tab -->
		<TabsPrimitive.Content value="rollbacks" class={tabContentClass}>
			<div class="flex flex-col gap-6">
				<Card>
					<CardHeader>
						<CardTitle class="text-base">Rollback Settings</CardTitle>
					</CardHeader>
					<CardContent>
						<SettingsForm
							fields={rollbackFields}
							resource={app}
							read={readRollback}
							write={writeRollback}
							submitLabel="Save Rollback Settings"
						/>
					</CardContent>
				</Card>

				<Card>
					<CardHeader>
						<CardTitle class="text-base">Rollbacks</CardTitle>
						<CardDescription class="text-sm text-muted-foreground">
							The snapshots of this application. Restoring one redeploys its image with no rebuild.
						</CardDescription>
					</CardHeader>
					<CardContent>
						{#if rollbacks.length === 0}
							<p class="text-sm text-muted-foreground text-center py-8">
								No rollbacks yet. A deploy of an application that keeps snapshots makes one.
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
					{#if restoreRollbackMut.isError}
						<p role="alert" class="mt-3 text-sm text-destructive">{restoreRollbackMut.error}</p>
					{/if}
				</CardContent>
			</Card>
			</div>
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
												<Button variant="ghost" size="sm" onclick={() => (runsOf = runsOf?.id === vb.id ? null : vb)}>
													{runsOf?.id === vb.id ? "Hide history" : "History"}
												</Button>
												<Button variant="ghost" size="sm" onclick={() => deleteVolumeBackupMut.mutate(vb.id)}>
													<Trash2 class="size-4 text-destructive" />
												</Button>
											</td>
										</tr>
									{/each}
								</tbody>
							</table>
						</div>
						{#if runsOf}
							<div class="mt-4">
								<VolumeBackupRuns backupId={runsOf.id} name={runsOf.name} />
							</div>
						{/if}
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
		<TabsPrimitive.Content value="health-monitor" class={tabContentClass}>
			<HealthMonitor appId={serviceId} />
		</TabsPrimitive.Content>

		<TabsPrimitive.Content value="monitoring" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<TrafficTable title="Traffic" data={trafficQuery.data} loading={trafficQuery.isLoading} error={trafficQuery.error} />
			<div class="border-t my-2"></div>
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
	<TabsPrimitive.Content value="advanced" class={tabContentClass}>
		<div class="grid grid-cols-1 md:grid-cols-2 gap-6">
			<Card>
				<CardHeader>
					<CardTitle class="text-base">Clone</CardTitle>
					<CardDescription class="text-sm text-muted-foreground">
						A copy of the application: its configuration and its mounts, with no domain.
					</CardDescription>
				</CardHeader>
				<CardContent>
					<ResourceForm
						fields={cloneFields}
						values={cloneValues}
						submitLabel="Clone Application"
						pendingLabel="Cloning…"
						pending={cloneMut.isPending}
						error={cloneMut.error}
						fieldErrors={cloneMut.fields}
						onsubmit={(values) => cloneMut.mutate(values)}
					/>
				</CardContent>
			</Card>

			<Card>
				<CardHeader>
					<CardTitle class="text-base">Move to Another Environment</CardTitle>
				</CardHeader>
				<CardContent>
					<ResourceForm
						fields={moveFields}
						values={moveValues}
						submitLabel="Move"
						pendingLabel="Moving…"
						pending={moveMut.isPending}
						error={moveMut.error}
						fieldErrors={moveMut.fields}
						onsubmit={(values) => moveMut.mutate(values)}
					/>
				</CardContent>
			</Card>

			<Card>
				<CardHeader>
					<CardTitle class="text-base">Move to Another Server</CardTitle>
					<CardDescription class="text-sm text-muted-foreground">
						Queues a job that moves the application's data to the server, then switches it over.
					</CardDescription>
				</CardHeader>
				<CardContent>
					<ResourceForm
						fields={moveServerFields}
						values={moveServerValues}
						submitLabel="Move"
						pendingLabel="Queuing…"
						pending={moveServerMut.isPending}
						error={moveServerMut.error}
						fieldErrors={moveServerMut.fields}
						onsubmit={(values) => moveServerMut.mutate(values)}
					/>
					{#if lastTransfer}
						<p role="status" class="mt-3 text-sm text-muted-foreground">
							Transfer {lastTransfer.id}: {lastTransfer.status}, {lastTransfer.phase}
						</p>
					{/if}
				</CardContent>
			</Card>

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
<Dialog open={showAddDomain} onOpenChange={(v) => (showAddDomain = v)}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Add Domain</DialogTitle>
			<DialogDescription>
				Add a custom domain to access this application.
			</DialogDescription>
		</DialogHeader>
		<ResourceForm
			fields={newDomainFields}
			bind:values={newDomain}
			submitLabel="Add Domain"
			pendingLabel="Adding…"
			pending={addDomainMut.isPending}
			error={addDomainMut.error}
			fieldErrors={addDomainMut.fields}
			onsubmit={() => addDomainMut.mutate()}
			oncancel={() => (showAddDomain = false)}
		/>
		<DomainDnsNote domain={addedDomain} />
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
