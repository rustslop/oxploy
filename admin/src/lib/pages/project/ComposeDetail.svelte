<script lang="ts">
	import VolumeBackupRuns from "$lib/components/shared/VolumeBackupRuns.svelte";
	import { untrack } from "svelte";
	import { push } from "svelte-spa-router";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import {
		ArrowLeft,
		Play,
		Square,
		Trash2,
		CircuitBoard,
		Save,
		RotateCcw,
		Container,
		FileCode,
		CheckCircle,
		AlertCircle,
		BookOpen,
		ChevronDown,
		Globe,
		Plus,
		Variable,
		ScrollText,
		Settings,
		Lock,
		Terminal,
		GitCommitHorizontal,
	} from "lucide-svelte";
	import {
		Card,
		CardHeader,
		CardTitle,
		CardContent,
	} from "$lib/components/ui/card";
	import { Button } from "$lib/components/ui/button";
	import { Badge } from "$lib/components/ui/badge";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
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
		certificatesApi,
		composeApi,
		deploymentsApi,
		destinationsApi,
		dockerApi,
		domainsApi,
		backupApi,
		volumeBackupApi,
		schedulesApi,
		trafficApi,
		apiFetchRaw,
		type Compose,
		type Schedule,
		type Deployment,
		type Domain,
		type Backup,
		type VolumeBackup,
	} from "$lib/api/client";
	import TerminalComponent from "$lib/components/Terminal.svelte";
	import ComposeServices from "./ComposeServices.svelte";
	import ComposeOptions from "./ComposeOptions.svelte";
	import TrafficTable from "$lib/components/shared/TrafficTable.svelte";
	import DomainDnsNote from "$lib/components/shared/DomainDnsNote.svelte";
	import EnvVars from "$lib/components/shared/EnvVars.svelte";

	let { params }: { params: { projectId: string; envId: string; serviceId: string } } = $props();
	const projectId = $derived(params.projectId);
	const envId = $derived(params.envId);
	const serviceId = $derived(params.serviceId);

let activeTab = $state("general");
// The file behind the Services tab may be read from a clone of the compose's repository, so it is
// read when the tab is first opened and not on every visit to the page.
let servicesOpened = $state(false);
let showDelete = $state(false);
	let editContent = $state("");
	let savedContent = $state("");
	let editorEl: HTMLTextAreaElement | undefined = $state();

	// Domains tab state
	let showAddDomain = $state(false);
	// The last domain the form stored, with what the API answered about its DNS.
	let addedDomain = $state<Domain | null>(null);
	let domainHost = $state("");
	let domainPort = $state(80);
	let domainPath = $state("");
	let domainHttps = $state(true);
	let domainCertType = $state("none");
	let domainCertificateId = $state("");
	const certificatesQuery = useQuery(() => certificatesApi.list());

	// Logs tab state
	let selectedLogDeploymentId = $state<string | null>(null);
	let logContent = $state("");
	let logAutoScroll = $state(true);
	let logsEl: HTMLDivElement | undefined = $state();

	// Advanced tab state — removed with J-26 (see note above the compose
	// mutations): the BE compose contract has no build_type/limit fields.

	const templates = [
		{
			name: "WordPress",
			content: `services:
  wordpress:
    image: wordpress:latest
    ports:
      - "8080:80"
    environment:
      WORDPRESS_DB_HOST: db
      WORDPRESS_DB_USER: wordpress
      WORDPRESS_DB_PASSWORD: wordpress
      WORDPRESS_DB_NAME: wordpress
    depends_on:
      - db
  db:
    image: mariadb:11
    environment:
      MYSQL_ROOT_PASSWORD: rootpass
      MYSQL_DATABASE: wordpress
      MYSQL_USER: wordpress
      MYSQL_PASSWORD: wordpress
    volumes:
      - db_data:/var/lib/mysql
volumes:
  db_data:
`,
		},
		{
			name: "Next.js",
			content: `services:
  nextjs:
    image: node:20-alpine
    working_dir: /app
    command: npm run dev
    ports:
      - "3000:3000"
    volumes:
      - ./:/app
    environment:
      NODE_ENV: development
`,
		},
		{
			name: "Django + Postgres",
			content: `services:
  web:
    build: .
    command: python manage.py runserver 0.0.0.0:8000
    volumes:
      - .:/code
    ports:
      - "8000:8000"
    environment:
      - DJANGO_ENV=development
    depends_on:
      - db
  db:
    image: postgres:16
    environment:
      POSTGRES_DB: myapp
      POSTGRES_USER: admin
      POSTGRES_PASSWORD: secret
    volumes:
      - pgdata:/var/lib/postgresql/data
volumes:
  pgdata:
`,
		},
		{
			name: "Laravel",
			content: `services:
  app:
    image: laravelsail/php82-composer:latest
    working_dir: /var/www/html
    ports:
      - "8000:8000"
    volumes:
      - ./:/var/www/html
    command: php artisan serve --host=0.0.0.0 --port=8000
  mysql:
    image: mysql:8
    environment:
      MYSQL_ROOT_PASSWORD: root
      MYSQL_DATABASE: laravel
    ports:
      - "3306:3306"
`,
		},
		{
			name: "MeiliSearch",
			content: `services:
  meilisearch:
    image: getmeili/meilisearch:v1.6
    ports:
      - "7700:7700"
    environment:
      MEILI_MASTER_KEY: masterKeyChangeMe
    volumes:
      - meili_data:/meili_data
volumes:
  meili_data:
`,
		},
	];

	const composeQuery = useQuery(() => composeApi.get(serviceId));
	// plan task 13 — schedules linked to this compose
	const allSchedulesQuery = useQuery(() => schedulesApi.list());
	const composeSchedules = $derived(
		(allSchedulesQuery.data ?? []).filter((s: Schedule) => s.service_id === serviceId),
	);
	let scheduleName = $state("");
	let scheduleCron = $state("");
	const createScheduleMut = useMutation(
		() =>
			schedulesApi.create({
				name: scheduleName,
				cron_expression: scheduleCron,
				schedule_type: "compose",
				service_id: serviceId,
			}),
		{
			onSuccess: () => {
				scheduleName = "";
				scheduleCron = "";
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
	const deploymentsQuery = useQuery(() => deploymentsApi.listByCompose(serviceId));

	const compose = $derived(composeQuery.data as Compose | null);
	const deployments = $derived((deploymentsQuery.data as Deployment[] | null) || []);

	const deployMut = useMutation(
		(_v: void) => composeApi.deploy(serviceId),
		{
			onSuccess: () => {
				composeQuery.refetch();
				deploymentsQuery.refetch();
			},
		},
	);

	const stopMut = useMutation(
		(_v: void) => composeApi.stop(serviceId),
		{ onSuccess: () => composeQuery.refetch() },
	);

	const startMut = useMutation(
		(_v: void) => composeApi.start(serviceId),
		{ onSuccess: () => composeQuery.refetch() },
	);

	const deleteMut = useMutation(
		(_v: void) => composeApi.delete(serviceId),
		{
			onSuccess: () => {
				push(`/dashboard/project/${projectId}/environment/${envId}`);
			},
		},
	);

	const updateMut = useMutation(
		(_v: void) => composeApi.update(serviceId, { compose_content: editContent }),
		{ onSuccess: () => composeQuery.refetch() },
	);

	// An edit of a Git-backed compose goes back to its repository as a commit (CMP-020).
	let commitMessage = $state("");
	let committed = $state<{ commit: string; branch: string } | null>(null);
	const commitMut = useMutation(
		(_v: void) =>
			composeApi.commit(serviceId, { content: editContent, message: commitMessage.trim() || undefined }),
		{
			onSuccess: (result) => {
				committed = result;
				composeQuery.refetch();
			},
		},
	);

	const containersQuery = useQuery(() => dockerApi.containers(), 10_000);

	const composeContainers = $derived(
		(containersQuery.data || []).filter((c) =>
			c.Names?.some((n) => n.includes(compose?.name || "___never___")),
		),
	);

	const startContainerMut = useMutation(
		(id: string) => dockerApi.startContainer(id),
		{ onSuccess: () => containersQuery.refetch() },
	);

	const stopContainerMut = useMutation(
		(id: string) => dockerApi.stopContainer(id),
		{ onSuccess: () => containersQuery.refetch() },
	);

	const restartContainerMut = useMutation(
		(id: string) => dockerApi.restartContainer(id),
		{ onSuccess: () => containersQuery.refetch() },
	);

	// Domains
	const domainsQuery = useQuery(() => domainsApi.listByCompose(serviceId));

	const trafficQuery = useQuery(() => trafficApi.compose(serviceId));

	const domains = $derived((domainsQuery.data as Domain[] | null) || []);

	const createDomainMut = useMutation(
		(_v: void) =>
			domainsApi.create({
				host: domainHost,
				port: domainPort,
				path: domainPath || undefined,
				https: domainHttps,
				certificate_type: domainCertType !== "none" ? domainCertType : undefined,
				certificate_id: domainCertType === "custom" && domainCertificateId ? domainCertificateId : undefined,
				compose_id: serviceId,
			}),
		{
			// The form stays open: its answer says how the DNS of the host stands.
			onSuccess: (domain) => {
				addedDomain = domain;
				domainsQuery.refetch();
				resetDomainForm();
			},
		},
	);

	const deleteDomainMut = useMutation(
		(id: string) => domainsApi.delete(id),
		{ onSuccess: () => domainsQuery.refetch() },
	);

	const toggleDomainMut = useMutation(
		(id: string) => domainsApi.toggle(id),
		{ onSuccess: () => domainsQuery.refetch() },
	);

	const primaryDomainMut = useMutation(
		(arg: { id: string; primary: boolean }) =>
			arg.primary ? domainsApi.unsetPrimary(arg.id) : domainsApi.setPrimary(arg.id),
		{ onSuccess: () => domainsQuery.refetch() },
	);

	// Backups (P17.S18): listed by the compose's app_name, the name the
	// backup row keeps; the old service_id query was ignored by the API and
	// listed every backup of the instance.
	const backupsQuery = useQuery(async () => {
		const appName = compose?.app_name;
		if (!appName) return [] as Backup[];
		return backupApi.listByApp(appName) as Promise<Backup[]>;
	});
	let lastBackupApp = "";
	$effect(() => {
		const name = compose?.app_name ?? "";
		if (!name || name === lastBackupApp) return;
		lastBackupApp = name;
		untrack(() => void backupsQuery.refetch());
	});
	const backups = $derived((backupsQuery.data as Backup[] | null) || []);

	let showCreateBackup = $state(false);
	let backupSchedule = $state("");
	let backupDatabase = $state("");
	let backupDestinationId = $state("");
	let backupReplicaDestinationId = $state("");

	const createBackupMut = useMutation(
		(_v: void) => backupApi.create({
			service_type: "compose",
			service_id: serviceId,
			database: backupDatabase || undefined,
			schedule: backupSchedule || undefined,
			destination_id: backupDestinationId || undefined,
			replica_destination_id: backupReplicaDestinationId || undefined,
		}),
		{
			onSuccess: () => {
				backupsQuery.refetch();
				showCreateBackup = false;
				backupSchedule = "";
				backupDatabase = "";
				backupDestinationId = "";
				backupReplicaDestinationId = "";
			},
		},
	);

	const deleteBackupMut = useMutation(
		(id: string) => backupApi.delete(id),
		{ onSuccess: () => backupsQuery.refetch() },
	);

	// Volume Backups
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
			service_type: "compose",
			app_name: compose?.name ?? "",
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

	// Environment: the variables are one table of their own (`EnvVars.svelte`), which reads them
	// from the API and changes one at a time.
	const onEnvWritten = () => composeQuery.refetch();

	// Logs
	function fetchLogs(deploymentId: string) {
		selectedLogDeploymentId = deploymentId;
		logContent = "Loading logs...";
		deploymentsApi.get(deploymentId).then((dep) => {
			if (dep.log_path) {
				apiFetchRaw(`/deployments/${deploymentId}/logs`)
					.then((res) => res.text())
					.then((text) => {
						logContent = text || "No logs available.";
					})
					.catch(() => {
						logContent = "Failed to load logs.";
					});
			} else {
				logContent = "No log path recorded for this deployment.";
			}
		});
	}

	$effect(() => {
		if (logAutoScroll && logsEl) {
			logsEl.scrollTop = logsEl.scrollHeight;
		}
	});

	// Advanced — J-26: BE UpdateComposeRequest (routers/compose.rs:327)
	// carries NO build_type/cpu_limit/memory_limit/registry_url and the
	// compose entity has no such columns (verified: entities/compose.rs) —
	// the previous Advanced save was a silent no-op. Compose services have
	// no application_id, so retargeting those controls to the application
	// PATCH (J-16 string limits) is not possible on this page; the controls
	// are dropped and the tab explains where these settings live.

	const isDirty = $derived(editContent !== savedContent);

	const yamlValid = $derived(() => {
		const trimmed = editContent.trim();
		if (trimmed === "") return true;
		return (
			trimmed.startsWith("services:") ||
			trimmed.startsWith("version:") ||
			trimmed.startsWith("x-")
		);
	});

	const lineCount = $derived(
		editContent.split("\n").length,
	);

	function applyTemplate(content: string) {
		editContent = content;
	}

	function resetContent() {
		editContent = savedContent;
	}

	function handleKeydown(e: KeyboardEvent) {
		if ((e.metaKey || e.ctrlKey) && e.key === "s") {
			e.preventDefault();
			if (isDirty && !updateMut.isPending) {
				updateMut.mutate();
			}
			return;
		}
		if (e.key === "Tab") {
			e.preventDefault();
			const el = e.target as HTMLTextAreaElement;
			const start = el.selectionStart;
			const end = el.selectionEnd;
			editContent =
				editContent.substring(0, start) +
				"  " +
				editContent.substring(end);
			requestAnimationFrame(() => {
				el.selectionStart = el.selectionEnd = start + 2;
			});
			return;
		}
		if (e.key === "Enter") {
			e.preventDefault();
			const el = e.target as HTMLTextAreaElement;
			const start = el.selectionStart;
			const lineStart = editContent.lastIndexOf("\n", start - 1) + 1;
			const currentLine = editContent.substring(lineStart, start);
			const indent = currentLine.match(/^(\s*)/)?.[1] ?? "";
			const extraIndent =
				currentLine.trimEnd().endsWith(":") ? "  " : "";
			const insertion = "\n" + indent + extraIndent;
			editContent =
				editContent.substring(0, start) +
				insertion +
				editContent.substring(el.selectionEnd);
			requestAnimationFrame(() => {
				el.selectionStart = el.selectionEnd =
					start + insertion.length;
			});
		}
	}

	$effect(() => {
		if (compose?.compose_content !== undefined && savedContent === "") {
			editContent = compose.compose_content || "";
			savedContent = compose.compose_content || "";
		}
	});

	$effect(() => {
		if (updateMut.isSuccess) {
			savedContent = editContent;
		}
	});

	function statusColor(status: string): string {
		switch (status) {
			case "running":
				return "bg-green-500";
			case "idle":
				return "bg-yellow-500";
			case "error":
				return "bg-red-500";
			default:
				return "bg-gray-400";
		}
	}

	function containerStateDot(state: string): string {
		switch (state) {
			case "running":
				return "bg-emerald-500";
			case "exited":
				return "bg-red-500";
			case "paused":
				return "bg-amber-500";
			case "restarting":
				return "bg-amber-500";
			default:
				return "bg-muted-foreground/40";
		}
	}

	function containerStateVariant(state: string): "default" | "secondary" | "destructive" | "outline" {
		switch (state) {
			case "running":
				return "default";
			case "exited":
				return "destructive";
			case "paused":
				return "secondary";
			default:
				return "secondary";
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

	function resetDomainForm() {
		domainHost = "";
		domainPort = 80;
		domainPath = "";
		domainHttps = true;
		domainCertType = "none";
		domainCertificateId = "";
	}

	function openAddDomain() {
		resetDomainForm();
		addedDomain = null;
		showAddDomain = true;
	}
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
				<CircuitBoard class="size-5 text-muted-foreground" />
				<div>
					<h1 class="text-2xl font-bold tracking-tight">{compose?.name || "Loading..."}</h1>
					{#if compose?.description}
						<p class="text-sm text-muted-foreground">{compose.description}</p>
					{/if}
				</div>
			</div>
		</div>
		<div class="flex items-center gap-2">
			<Badge variant="outline" class="font-mono text-xs">
				{compose?.compose_status || "unknown"}
			</Badge>
			<Button
				size="sm"
				variant="outline"
				onclick={() => deployMut.mutate()}
				disabled={deployMut.isPending}
			>
				<Play class="mr-1 size-3" />
				Deploy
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
					<DropdownMenuSeparator />
					<DropdownMenuItem class="text-destructive" onclick={() => (showDelete = true)}>
						<Trash2 class="mr-2 size-4" />
						Delete
					</DropdownMenuItem>
				</DropdownMenuContent>
			</DropdownMenu>
		</div>
	</div>

	<!-- Tabs -->
	<TabsPrimitive.Root value={activeTab} onValueChange={(v: string) => { activeTab = v; if (v === "services") servicesOpened = true; }}>
		<TabsPrimitive.List class="inline-flex h-9 items-center justify-center rounded-lg bg-muted p-1 text-muted-foreground">
			<TabsPrimitive.Trigger value="general" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">General</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="compose" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Compose File</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="services" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Services</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="containers" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Containers</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="deployments" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Deployments</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="domains" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Domains</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="environment" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Environment</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="logs" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Logs</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="advanced" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Advanced</TabsPrimitive.Trigger>
				<TabsPrimitive.Trigger value="terminal" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Terminal</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="backups" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Backups</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="volume-backups" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Vol. Backups</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="schedules" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Schedules</TabsPrimitive.Trigger>
			<TabsPrimitive.Trigger value="traffic" class="inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow">Traffic</TabsPrimitive.Trigger>
		</TabsPrimitive.List>

		<TabsPrimitive.Content value="general" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader>
					<CardTitle class="text-base">Service Info</CardTitle>
				</CardHeader>
				<CardContent class="space-y-3">
					<div class="flex justify-between text-sm">
						<span class="text-muted-foreground">Status</span>
						<div class="flex items-center gap-1.5">
							<span class="size-2 rounded-full {statusColor(compose?.compose_status || '')}"></span>
							<span>{compose?.compose_status || "unknown"}</span>
						</div>
					</div>
					<div class="flex justify-between text-sm">
						<span class="text-muted-foreground">Source Type</span>
						<Badge variant="secondary">{compose?.compose_source_type || "-"}</Badge>
					</div>
					<div class="flex justify-between text-sm">
						<span class="text-muted-foreground">Created</span>
						<span>{formatDate(compose?.created_at || null)}</span>
					</div>
				</CardContent>
			</Card>
		</TabsPrimitive.Content>
		{#if compose}
			<ComposeOptions {compose} onSaved={() => composeQuery.refetch()} />
		{/if}

		<TabsPrimitive.Content value="compose" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader class="flex flex-row items-center justify-between">
					<div class="flex items-center gap-3">
						<CardTitle class="text-base flex items-center gap-2">
							<FileCode class="size-4 text-muted-foreground" />
							Docker Compose File
						</CardTitle>
						{#if editContent.trim()}
							<Badge variant={yamlValid() ? "default" : "destructive"} class="gap-1 text-xs">
								{#if yamlValid()}
									<CheckCircle class="size-3" />
									Valid
								{:else}
									<AlertCircle class="size-3" />
									Invalid
								{/if}
							</Badge>
						{/if}
						{#if isDirty}
							<Badge variant="outline" class="text-xs text-amber-500 border-amber-500/40">Unsaved</Badge>
						{/if}
					</div>
					<div class="flex flex-wrap items-center gap-2">
					{#if compose && compose.compose_source_type !== "raw"}
						<div class="flex items-center gap-2">
							<Input
								aria-label="Commit message"
								placeholder="Commit message"
								class="h-8 w-56"
								bind:value={commitMessage}
								disabled={commitMut.isPending}
							/>
							<Button
								size="sm"
								variant="outline"
								disabled={commitMut.isPending}
								title="Commit this file to the repository, on the compose's branch"
								onclick={() => {
									committed = null;
									commitMut.mutate();
								}}
							>
								<GitCommitHorizontal class="mr-1 size-3" />
								{commitMut.isPending ? "Committing..." : "Commit to repository"}
							</Button>
						</div>
					{/if}
						<DropdownMenu>
							<DropdownMenuTrigger>
								<Button size="sm" variant="outline" class="gap-1">
									<BookOpen class="size-3" />
									Templates
									<ChevronDown class="size-3" />
								</Button>
							</DropdownMenuTrigger>
							<DropdownMenuContent align="end">
								{#each templates as tpl}
									<DropdownMenuItem onclick={() => applyTemplate(tpl.content)}>
										{tpl.name}
									</DropdownMenuItem>
								{/each}
							</DropdownMenuContent>
						</DropdownMenu>
						<Button
							size="sm"
							variant="outline"
							onclick={resetContent}
							disabled={!isDirty}
						>
							<RotateCcw class="mr-1 size-3" />
							Reset
						</Button>
						<Button
							size="sm"
							onclick={() => updateMut.mutate()}
							disabled={!isDirty || updateMut.isPending}
						>
							<Save class="mr-1 size-3" />
							{updateMut.isPending ? "Saving..." : "Save"}
						</Button>
					</div>
				</CardHeader>
				{#if commitMut.error}
					<p role="alert" class="px-6 pt-3 text-sm text-destructive">
						{Object.values(commitMut.fields).flat().join(" ") || commitMut.error}
					</p>
				{:else if commitMut.isSuccess}
					<p role="status" class="px-6 pt-3 text-sm text-emerald-600">
						Committed and pushed to {committed?.branch} as {committed?.commit.slice(0, 7)}. The next deploy clones it.
					</p>
				{/if}
				<CardContent class="p-0">
					<div class="relative flex rounded-b-lg overflow-hidden border">
						<!-- Line numbers -->
						<div class="select-none overflow-hidden bg-zinc-900 py-3 px-2 text-right font-mono text-xs leading-[1.65rem] text-zinc-600 border-r border-zinc-800 min-w-[3rem]">
							{#each Array(lineCount) as _, i}
								<div class="pr-2">{i + 1}</div>
							{/each}
						</div>
						<!-- Editor textarea -->
						<textarea
							bind:this={editorEl}
							bind:value={editContent}
							spellcheck="false"
							autocomplete="off"
							autocapitalize="off"
							onkeydown={handleKeydown}
							class="flex-1 resize-none bg-zinc-950 p-3 font-mono text-sm leading-[1.65rem] text-green-400 outline-none placeholder:text-zinc-700 min-h-[28rem]"
							placeholder={'services:\n  app:\n    image: nginx:latest\n    ports:\n      - "80:80"'}
						></textarea>
					</div>
				</CardContent>
			</Card>
		</TabsPrimitive.Content>

		<TabsPrimitive.Content value="services" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader>
					<CardTitle class="text-base">Services</CardTitle>
				</CardHeader>
				<CardContent>
					{#if servicesOpened}
						<ComposeServices composeId={serviceId} />
					{:else}
						<p role="status" class="text-sm text-muted-foreground">Loading…</p>
					{/if}
				</CardContent>
			</Card>
		</TabsPrimitive.Content>

		<TabsPrimitive.Content value="containers" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader>
					<CardTitle class="text-base">Containers</CardTitle>
				</CardHeader>
				<CardContent>
					{#if containersQuery.isLoading}
						<div class="rounded-xl border">
							<table class="w-full text-sm">
								<thead>
									<tr class="border-b bg-muted/30">
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Name</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Image</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">State</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Status</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Actions</th>
									</tr>
								</thead>
								<tbody class="divide-y">
									{#each Array(3) as _}
										<tr>
											<td class="px-4 py-3"><div class="h-4 w-28 rounded bg-muted animate-pulse"></div></td>
											<td class="px-4 py-3"><div class="h-4 w-36 rounded bg-muted animate-pulse"></div></td>
											<td class="px-4 py-3"><div class="h-4 w-16 rounded bg-muted animate-pulse"></div></td>
											<td class="px-4 py-3"><div class="h-4 w-20 rounded bg-muted animate-pulse"></div></td>
											<td class="px-4 py-3"><div class="h-4 w-24 rounded bg-muted animate-pulse"></div></td>
										</tr>
									{/each}
								</tbody>
							</table>
						</div>
					{:else if composeContainers.length === 0}
						<div class="flex flex-col items-center justify-center gap-3 py-20 text-center text-sm text-muted-foreground">
							<Container class="size-8 opacity-40" />
							<span>No containers found for this compose service.</span>
						</div>
					{:else}
						<div class="rounded-xl border">
							<table class="w-full text-sm">
								<thead>
									<tr class="border-b bg-muted/30">
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Name</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Image</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">State</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Status</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Actions</th>
									</tr>
								</thead>
								<tbody class="divide-y">
									{#each composeContainers as c (c.Id)}
										<tr class="hover:bg-muted/40 transition-colors">
											<td class="px-4 py-3 font-medium">{c.Names?.[0]?.replace(/^\//, "") ?? "-"}</td>
											<td class="px-4 py-3 text-muted-foreground font-mono text-xs">{c.Image}</td>
											<td class="px-4 py-3">
												<span class="inline-flex items-center gap-1.5">
													<span class="size-2 rounded-full {containerStateDot(c.State)}" aria-hidden="true"></span>
													<Badge variant={containerStateVariant(c.State)}>{c.State}</Badge>
												</span>
											</td>
											<td class="px-4 py-3 text-muted-foreground text-xs">{c.Status}</td>
											<td class="px-4 py-3">
												<div class="flex gap-2">
													<Button
														variant="ghost"
														size="sm"
														onclick={() => startContainerMut.mutate(c.Id)}
														disabled={c.State === "running" || startContainerMut.isPending}
													>
														<Play class="size-4" />
													</Button>
													<Button
														variant="ghost"
														size="sm"
														onclick={() => stopContainerMut.mutate(c.Id)}
														disabled={c.State !== "running" || stopContainerMut.isPending}
													>
														<Square class="size-4" />
													</Button>
													<Button
														variant="ghost"
														size="sm"
														onclick={() => restartContainerMut.mutate(c.Id)}
														disabled={restartContainerMut.isPending}
													>
														<RotateCcw class="size-4" />
													</Button>
												</div>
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
									<div>
										<p class="text-sm font-medium">{dep.title}</p>
										<p class="text-xs text-muted-foreground">{formatDate(dep.created_at)}</p>
									</div>
									<Badge variant="secondary">{dep.status || "pending"}</Badge>
								</div>
							{/each}
						</div>
					{/if}
				</CardContent>
			</Card>
		</TabsPrimitive.Content>

		<TabsPrimitive.Content value="domains" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader class="flex flex-row items-center justify-between">
					<CardTitle class="text-base flex items-center gap-2">
						<Globe class="size-4 text-muted-foreground" />
						Domains
					</CardTitle>
					<Button size="sm" onclick={openAddDomain}>
						<Plus class="mr-1 size-3" />
						Add Domain
					</Button>
				</CardHeader>
				<CardContent>
					{#if domainsQuery.isLoading}
						<div class="space-y-2">
							{#each Array(3) as _}
								<div class="h-12 rounded-lg border bg-muted animate-pulse"></div>
							{/each}
						</div>
					{:else if domains.length === 0}
						<div class="flex flex-col items-center justify-center gap-3 py-16 text-center text-sm text-muted-foreground">
							<Globe class="size-8 opacity-40" />
							<span>No domains configured for this compose service.</span>
							<Button size="sm" variant="outline" onclick={openAddDomain}>
								<Plus class="mr-1 size-3" />
								Add your first domain
							</Button>
						</div>
					{:else}
						<div class="space-y-2">
							{#if toggleDomainMut.error}<p role="alert" class="text-sm text-destructive">{toggleDomainMut.error}</p>{/if}
							{#if primaryDomainMut.error}<p role="alert" class="text-sm text-destructive">{primaryDomainMut.error}</p>{/if}
							{#each domains as domain (domain.id)}
								<div class="flex items-center justify-between rounded-lg border p-4">
									<div class="flex flex-col gap-1">
										<div class="flex items-center gap-2">
											<span class="text-sm font-medium">{domain.https ? "https" : "http"}://{domain.host}{domain.path || ""}</span>
											{#if domain.https}
												<Badge variant="default" class="gap-1 text-xs">
													<Lock class="size-3" />
													HTTPS
												</Badge>
											{:else}
												<Badge variant="secondary" class="text-xs">HTTP</Badge>
											{/if}
											{#if domain.certificate_type}
												<Badge variant="outline" class="text-xs">{domain.certificate_type}</Badge>
												{#if domain.is_primary}<Badge>Primary</Badge>{/if}
												{#if !domain.enabled}<Badge variant="destructive">Off</Badge>{/if}
											{/if}
										</div>
										<span class="text-xs text-muted-foreground">Port: {domain.port}</span>
									</div>
																		<div class="flex items-center gap-1">
										<Button variant="outline" size="sm" disabled={toggleDomainMut.isPending} onclick={() => toggleDomainMut.mutate(domain.id)}>{domain.enabled ? "Switch off" : "Switch on"}</Button>
										<Button variant="outline" size="sm" disabled={primaryDomainMut.isPending} onclick={() => primaryDomainMut.mutate({ id: domain.id, primary: domain.is_primary })}>{domain.is_primary ? "Unset primary" : "Make primary"}</Button>
										<Button
										variant="ghost"
										size="sm"
										class="text-destructive hover:text-destructive"
										onclick={() => deleteDomainMut.mutate(domain.id)}
										disabled={deleteDomainMut.isPending}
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

		<TabsPrimitive.Content value="environment" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader>
					<CardTitle class="text-base flex items-center gap-2">
						<Variable class="size-4 text-muted-foreground" />
						Environment Variables
					</CardTitle>
				</CardHeader>
				<CardContent>
					<EnvVars scope="compose" id={serviceId} onwritten={onEnvWritten} />
				</CardContent>
			</Card>
		</TabsPrimitive.Content>

		<TabsPrimitive.Content value="logs" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader class="flex flex-row items-center justify-between">
					<CardTitle class="text-base flex items-center gap-2">
						<ScrollText class="size-4 text-muted-foreground" />
						Deployment Logs
					</CardTitle>
					<div class="flex items-center gap-2">
						<select
							class="h-9 rounded-md border border-input bg-transparent px-3 py-1 text-sm ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2"
							value={selectedLogDeploymentId || ""}
							onchange={(e) => {
								const val = e.currentTarget.value;
								if (val) fetchLogs(val);
							}}
						>
							<option value="" disabled>Select a deployment</option>
							{#each deployments as dep (dep.id)}
								<option value={dep.id}>{dep.title} - {formatDate(dep.created_at)}</option>
							{/each}
						</select>
					</div>
				</CardHeader>
				<CardContent class="p-0">
					{#if deployments.length === 0}
						<div class="flex flex-col items-center justify-center gap-3 py-16 text-center text-sm text-muted-foreground">
							<ScrollText class="size-8 opacity-40" />
							<span>No deployments yet. Deploy this compose service to see logs.</span>
						</div>
					{:else if !selectedLogDeploymentId}
						<div class="flex flex-col items-center justify-center gap-3 py-16 text-center text-sm text-muted-foreground">
							<ScrollText class="size-8 opacity-40" />
							<span>Select a deployment from the dropdown to view its logs.</span>
						</div>
					{:else}
						<div class="relative">
							<div
								bind:this={logsEl}
								class="max-h-[32rem] overflow-y-auto bg-zinc-950 p-4 font-mono text-xs leading-relaxed text-zinc-300"
							>
								<pre class="whitespace-pre-wrap break-all">{logContent}</pre>
							</div>
						</div>
					{/if}
				</CardContent>
			</Card>
		</TabsPrimitive.Content>

		<TabsPrimitive.Content value="advanced" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader>
					<CardTitle class="text-base flex items-center gap-2">
						<Settings class="size-4 text-muted-foreground" />
						Advanced Settings
					</CardTitle>
				</CardHeader>
				<CardContent class="space-y-6">
					<!-- J-26: the compose API has no build_type/registry_url/resource
					     limit fields — those are application-level settings. The
					     previous controls silently saved nothing. -->
					<div class="rounded-lg border bg-muted/30 p-4 text-sm text-muted-foreground">
						<p class="font-medium text-foreground mb-1">Nothing to configure here yet</p>
						<p>
							Build type, registry URL and CPU/memory limits are per-application
							settings — open an application's Advanced tab to change them.
							Compose services are deployed from the YAML on the General tab.
						</p>
					</div>
				</CardContent>
			</Card>
		</TabsPrimitive.Content>

		<!-- Terminal Tab -->
		<TabsPrimitive.Content value="terminal" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			{#if compose?.server_id}
				{@const wsProto = typeof window !== 'undefined' && window.location.protocol === 'https:' ? 'wss:' : 'ws:'}
				<TerminalComponent wsUrl={`${wsProto}//${window.location.host}/ws/terminal?server_id=${compose.server_id}`} />
			{:else}
				<p class="text-sm text-muted-foreground">No server assigned. Assign a server to enable terminal access.</p>
			{/if}
		</TabsPrimitive.Content>

		<!-- Schedules Tab (plan task 13) -->
		<TabsPrimitive.Content value="traffic" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<TrafficTable title="Traffic" data={trafficQuery.data} loading={trafficQuery.isLoading} error={trafficQuery.error} />
		</TabsPrimitive.Content>

		<TabsPrimitive.Content value="schedules" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<div class="flex flex-col gap-6">
				<div class="grid grid-cols-1 md:grid-cols-3 gap-3 items-end">
					<div class="grid gap-2">
						<Label for="compose-schedule-name">Name</Label>
						<Input id="compose-schedule-name" placeholder="Nightly deploy" bind:value={scheduleName} />
					</div>
					<div class="grid gap-2">
						<Label for="compose-schedule-cron">Cron</Label>
						<Input id="compose-schedule-cron" placeholder="0 3 * * *" bind:value={scheduleCron} />
					</div>
					<Button
						variant="outline"
						onclick={() => createScheduleMut.mutate()}
						disabled={!scheduleName || !scheduleCron || createScheduleMut.isPending}
					>
						{createScheduleMut.isPending ? "Adding..." : "Add Schedule"}
					</Button>
				</div>
				{#if createScheduleMut.isError}
					<p class="text-sm text-destructive">{createScheduleMut.error}</p>
				{/if}

				{#if composeSchedules.length === 0}
					<div class="flex flex-col items-center justify-center gap-3 py-16 text-center text-sm text-muted-foreground">
						<span>No schedules linked to this compose.</span>
					</div>
				{:else}
					<div class="rounded-xl border overflow-hidden">
						<div class="grid grid-cols-[1fr_160px_100px] gap-4 px-5 py-3 border-b text-xs text-muted-foreground font-medium uppercase tracking-wider bg-muted/40">
							<span>Name</span>
							<span>Cron</span>
							<span class="text-right">Actions</span>
						</div>
						<div class="divide-y">
							{#each composeSchedules as schedule (schedule.id)}
								<div class="grid grid-cols-[1fr_160px_100px] gap-4 px-5 py-3.5 items-center hover:bg-muted/40 transition-colors">
									<span class="text-sm font-medium">{schedule.name}</span>
									<code class="text-xs bg-muted px-1.5 py-0.5 rounded w-fit">{schedule.cron_expression}</code>
									<span class="flex justify-end gap-1">
										<Button variant="ghost" size="xs" class="text-muted-foreground hover:text-foreground" onclick={() => runSchedule(schedule.id)} disabled={runningScheduleId === schedule.id} aria-label="Run schedule now" title="Run now">Run</Button>
										<Button variant="ghost" size="xs" class="text-muted-foreground hover:text-destructive" onclick={() => deleteScheduleMut.mutate(schedule.id)} aria-label="Delete schedule" title="Delete">Delete</Button>
									</span>
								</div>
							{/each}
						</div>
					</div>
				{/if}
			</div>
		</TabsPrimitive.Content>

		<!-- Backups Tab -->
		<TabsPrimitive.Content value="backups" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader class="flex flex-row items-center justify-between">
					<div>
						<CardTitle class="text-base">Backups</CardTitle>
					</div>
					<Button size="sm" onclick={() => { showCreateBackup = true; backupSchedule = ""; backupDatabase = ""; backupDestinationId = ""; backupReplicaDestinationId = ""; createBackupMut.reset(); }}>
						<Plus class="mr-1 size-3" /> Create Backup
					</Button>
				</CardHeader>
				<CardContent>
					{#if backupsQuery.isLoading}
						<div class="space-y-3">{#each Array(3) as _}<div class="h-14 bg-muted/30 rounded animate-pulse"></div>{/each}</div>
					{:else if backups.length === 0}
						<p class="text-sm text-muted-foreground text-center py-8">No backups configured.</p>
					{:else}
						<div class="rounded-lg border">
							<table class="w-full text-sm">
								<thead>
									<tr class="border-b bg-muted/30">
										<th class="text-left font-medium px-4 py-2.5 text-muted-foreground">Schedule</th>
										<th class="text-left font-medium px-4 py-2.5 text-muted-foreground">Status</th>
										<th class="text-right font-medium px-4 py-2.5 text-muted-foreground">Actions</th>
									</tr>
								</thead>
								<tbody class="divide-y">
									{#each backups as backup (backup.id)}
										<tr class="hover:bg-muted/40 transition-colors">
											<td class="px-4 py-3 font-mono text-xs">{backup.schedule || "Manual"}</td>
											<td class="px-4 py-3">
												<span class="inline-flex items-center gap-1.5">
													<span class="size-2 rounded-full {backup.enabled ? 'bg-emerald-500' : 'bg-muted-foreground/40'}"></span>
													{backup.enabled ? "Active" : "Inactive"}
												</span>
											</td>
											<td class="px-4 py-3 text-right">
												<Button variant="ghost" size="sm" onclick={() => deleteBackupMut.mutate(backup.id)}>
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

		<!-- Volume Backups Tab -->
		<TabsPrimitive.Content value="volume-backups" class="mt-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2">
			<Card>
				<CardHeader class="flex flex-row items-center justify-between">
					<div>
						<CardTitle class="text-base">Volume Backups</CardTitle>
					</div>
					<Button size="sm" onclick={() => { showCreateVolumeBackup = true; vbName = ""; vbVolumeName = ""; vbCron = ""; }}>
						<Plus class="mr-1 size-3" /> Add Backup
					</Button>
				</CardHeader>
				<CardContent>
					{#if volumeBackupsQuery.isLoading}
						<div class="space-y-3">{#each Array(3) as _}<div class="h-14 bg-muted/30 rounded animate-pulse"></div>{/each}</div>
					{:else if volumeBackups.length === 0}
						<p class="text-sm text-muted-foreground text-center py-8">No volume backups configured.</p>
					{:else}
						<div class="rounded-lg border">
							<table class="w-full text-sm">
								<thead>
									<tr class="border-b bg-muted/30">
										<th class="text-left font-medium px-4 py-2.5 text-muted-foreground">Name</th>
										<th class="text-left font-medium px-4 py-2.5 text-muted-foreground">Volume</th>
										<th class="text-left font-medium px-4 py-2.5 text-muted-foreground">Schedule</th>
										<th class="text-right font-medium px-4 py-2.5 text-muted-foreground">Actions</th>
									</tr>
								</thead>
								<tbody class="divide-y">
									{#each volumeBackups as vb (vb.id)}
										<tr class="hover:bg-muted/40 transition-colors">
											<td class="px-4 py-3 font-medium text-xs">{vb.name}</td>
											<td class="px-4 py-3 font-mono text-xs">{vb.volume_name}</td>
											<td class="px-4 py-3 font-mono text-xs">{vb.cron_expression}</td>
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
	</TabsPrimitive.Root>
</div>

<!-- Create Backup Dialog -->
<Dialog open={showCreateBackup} onOpenChange={(v) => { if (!v) showCreateBackup = false; }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Create Backup</DialogTitle>
			<DialogDescription>Configure a backup schedule for this compose service.</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-4 py-4">
			<div>
				<Label>Schedule (cron)</Label>
				<Input placeholder="0 2 * * *" bind:value={backupSchedule} />
			</div>
			<div>
				<Label>Database Name</Label>
				<Input placeholder="mydb" bind:value={backupDatabase} />
			</div>
			<div>
				<Label>Destination</Label>
				<select class="border-input focus-visible:border-ring focus-visible:ring-ring/50 flex h-9 w-full rounded-md border bg-transparent px-3 py-1 text-sm shadow-sm outline-none" bind:value={backupDestinationId}>
					<option value="">Choose a destination</option>
					{#each destinations as destination (destination.id)}
						<option value={destination.id}>{destination.name}</option>
					{/each}
				</select>
			</div>
			<div>
				<Label>Replica destination (optional)</Label>
				<select class="border-input focus-visible:border-ring focus-visible:ring-ring/50 flex h-9 w-full rounded-md border bg-transparent px-3 py-1 text-sm shadow-sm outline-none" bind:value={backupReplicaDestinationId}>
					<option value="">None</option>
					{#each destinations as destination (destination.id)}
						<option value={destination.id}>{destination.name}</option>
					{/each}
				</select>
			</div>
			{#if createBackupMut.error}<p role="alert" class="text-sm text-destructive">{createBackupMut.error}</p>{/if}
		</div>
		<DialogFooter>
			<Button variant="outline" onclick={() => (showCreateBackup = false)}>Cancel</Button>
			<Button onclick={() => createBackupMut.mutate()} disabled={createBackupMut.isPending}>
				{createBackupMut.isPending ? "Creating..." : "Create"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Create Volume Backup Dialog -->
<Dialog open={showCreateVolumeBackup} onOpenChange={(v) => { if (!v) showCreateVolumeBackup = false; }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Create Volume Backup</DialogTitle>
			<DialogDescription>Configure a scheduled volume backup for this compose service.</DialogDescription>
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

<!-- Delete Confirmation -->
<Dialog open={showDelete} onOpenChange={(v) => showDelete = v}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Delete Compose</DialogTitle>
			<DialogDescription>
				Are you sure you want to delete <strong>{compose?.name}</strong>?
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<Button variant="outline" onclick={() => (showDelete = false)}>Cancel</Button>
			<Button variant="destructive" onclick={() => deleteMut.mutate()} disabled={deleteMut.isPending}>
				{deleteMut.isPending ? "Deleting..." : "Delete"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Add Domain -->
<Dialog open={showAddDomain} onOpenChange={(v) => showAddDomain = v}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Add Domain</DialogTitle>
			<DialogDescription>
				Configure a custom domain for this compose service.
			</DialogDescription>
		</DialogHeader>
		<div class="space-y-4 py-2">
			<div class="space-y-2">
				<Label class="text-sm font-medium">Host</Label>
				<Input
					placeholder="app.example.com"
					value={domainHost}
					oninput={(e) => (domainHost = e.currentTarget.value)}
				/>
			</div>
			<div class="grid grid-cols-2 gap-4">
				<div class="space-y-2">
					<Label class="text-sm font-medium">Port</Label>
					<Input
						type="number"
						placeholder="80"
						value={String(domainPort)}
						oninput={(e) => (domainPort = parseInt(e.currentTarget.value) || 80)}
					/>
				</div>
				<div class="space-y-2">
					<Label class="text-sm font-medium">Path</Label>
					<Input
						placeholder="/ (optional)"
						value={domainPath}
						oninput={(e) => (domainPath = e.currentTarget.value)}
					/>
				</div>
			</div>
			<div class="grid grid-cols-2 gap-4">
				<div class="space-y-2">
					<Label class="text-sm font-medium">HTTPS</Label>
					<select
						class="h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2"
						value={domainHttps ? "true" : "false"}
						onchange={(e) => (domainHttps = e.currentTarget.value === "true")}
					>
						<option value="true">Enabled</option>
						<option value="false">Disabled</option>
					</select>
				</div>
				<div class="space-y-2">
					<Label class="text-sm font-medium">Certificate Type</Label>
					<select
						class="h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2"
						value={domainCertType}
						onchange={(e) => (domainCertType = e.currentTarget.value)}
					>
						<option value="none">None</option>
						<option value="letsencrypt">Let's Encrypt</option>
						<option value="custom">Custom</option>
					</select>
				{#if domainCertType === "custom"}
					<div class="space-y-2">
						<Label class="text-sm font-medium">Uploaded Certificate</Label>
						<select class="h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2" bind:value={domainCertificateId}>
							<option value="">None named</option>
							{#each certificatesQuery.data ?? [] as certificate (certificate.id)}<option value={certificate.id}>{certificate.name}</option>{/each}
						</select>
					</div>
				{/if}
				</div>
			</div>
		</div>
		<DomainDnsNote domain={addedDomain} />
		<DialogFooter>
			<Button variant="outline" onclick={() => { showAddDomain = false; resetDomainForm(); addedDomain = null; }}>Cancel</Button>
			<Button onclick={() => createDomainMut.mutate()} disabled={createDomainMut.isPending || !domainHost.trim()}>
				{createDomainMut.isPending ? "Adding..." : "Add Domain"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
