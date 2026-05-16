<script lang="ts">
	import { push } from "svelte-spa-router";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import {
		Plus,
		Search,
		Folder,
		CircuitBoard,
		MoreVertical,
		Link,
		GitBranch,
		Trash2,
		Globe,
		ChevronDown,
		ArrowLeft,
		Database,
		Play,
		Square,
		Rocket,
		CheckSquare,
		SortAsc,
		Server,
		Pencil,
	} from "lucide-svelte";
	import {
		Card,
		CardHeader,
		CardTitle,
		CardDescription,
		CardFooter,
	} from "$lib/components/ui/card";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Badge } from "$lib/components/ui/badge";
	import {
		DropdownMenu,
		DropdownMenuContent,
		DropdownMenuItem,
		DropdownMenuTrigger,
		DropdownMenuSeparator,
		DropdownMenuLabel,
		DropdownMenuSub,
		DropdownMenuSubContent,
		DropdownMenuSubTrigger,
	} from "$lib/components/ui/dropdown-menu";
	import {
		Dialog,
		DialogContent,
		DialogHeader,
		DialogTitle,
		DialogFooter,
		DialogDescription,
	} from "$lib/components/ui/dialog";
	import { Label } from "$lib/components/ui/label";
	import { Textarea } from "$lib/components/ui/textarea";
	import {
		environmentsApi,
		applicationsApi,
		composeApi,
		projectsApi,
		serversApi,
		postgresApi,
		mysqlApi,
		mariadbApi,
		mongoApi,
		redisApi,
		libsqlApi,
		databaseApis,
		type Application,
		type Compose,
		type Project,
		type Environment as EnvironmentType,
		type DatabaseService,
		type DatabaseServiceType,
	} from "$lib/api/client";

	let { params }: { params: { projectId: string; envId: string } } = $props();
	const projectId = $derived(params.projectId);
	const envId = $derived(params.envId);

	// ── State ─────────────────────────────────────────────────────────
	let search = $state("");
	let sortBy = $state<"recent" | "newest" | "oldest" | "name-asc" | "name-desc" | "type">("newest");
	let typeFilter = $state<ServiceType[]>([]);
	let serverFilter = $state<string>("all");
	let selectedIds = $state<Set<string>>(new Set());

	// Dialog state
	type DialogKind = "create-app" | "create-compose" | "create-db" | "delete" | "delete-bulk" | "dependencies" | null;
	let activeDialog = $state<DialogKind>(null);
	let deleteTarget = $state<{ id: string; type: ServiceType; name: string } | null>(null);
	let deleteConfirmInput = $state("");

	// Form state
	let newAppName = $state("");
	let newAppDesc = $state("");
	let newAppNameError = $state("");
	let newComposeName = $state("");
	let newComposeDesc = $state("");
	let newComposeContent = $state("");
	let newDbType = $state<DatabaseServiceType>("postgres");
	let newDbName = $state("");
	let newDbDesc = $state("");
	let newDbDbName = $state("");
	let newDbUser = $state("");
	let newDbPassword = $state("");
	let newDbRootPassword = $state("");

	// Dependencies state
	type ServiceDependency = {
		id: string;
		type: ServiceType;
		name: string;
		appName: string;
		dependencies: string[];
	};

	let dependenciesMap = $state<Map<string, string[]>>(new Map());
	let dependenciesSaving = $state(false);

	function loadDependencies() {
		const map = new Map<string, string[]>();
		for (const svc of services) {
			try {
				let deps: string[] = [];
				if (svc.type === "application") {
					const app = (appsQuery.data as Application[] | null)?.find((a: Application) => a.id === svc.id);
					if (app?.build_secrets) {
						const parsed = JSON.parse(app.build_secrets);
						if (parsed && Array.isArray(parsed._oxploy_dependencies)) {
							deps = parsed._oxploy_dependencies;
						}
					}
				} else if (svc.type === "compose") {
					const cmp = (composeQuery.data as Compose[] | null)?.find((c: Compose) => c.id === svc.id);
					if (cmp?.description) {
						try {
							const meta = JSON.parse(cmp.description);
							if (meta && Array.isArray(meta._oxploy_dependencies)) {
								deps = meta._oxploy_dependencies;
							}
						} catch { /* description is plain text */ }
					}
				}
				map.set(svc.id, deps);
			} catch {
				map.set(svc.id, []);
			}
		}
		dependenciesMap = map;
	}

	function toggleDependency(serviceId: string, depId: string) {
		const current = dependenciesMap.get(serviceId) ?? [];
		if (current.includes(depId)) {
			dependenciesMap.set(serviceId, current.filter((d) => d !== depId));
		} else {
			dependenciesMap.set(serviceId, [...current, depId]);
		}
	}

	async function saveDependencies() {
		dependenciesSaving = true;
		try {
			for (const svc of services) {
				const deps = dependenciesMap.get(svc.id) ?? [];
				if (svc.type === "application") {
					const app = (appsQuery.data as Application[] | null)?.find((a: Application) => a.id === svc.id);
					let existing: Record<string, unknown> = {};
					try { existing = JSON.parse(app?.build_secrets || "{}"); } catch { existing = {}; }
					existing._oxploy_dependencies = deps;
					await applicationsApi.update(svc.id, { build_secrets: JSON.stringify(existing) });
				} else if (svc.type === "compose") {
					const cmp = (composeQuery.data as Compose[] | null)?.find((c: Compose) => c.id === svc.id);
					let meta: Record<string, unknown> = {};
					try { meta = JSON.parse(cmp?.description || "{}"); } catch { meta = {}; }
					meta._oxploy_dependencies = deps;
					await composeApi.update(svc.id, { description: JSON.stringify(meta) });
				}
			}
			appsQuery.refetch();
			composeQuery.refetch();
			activeDialog = null;
		} catch (e) {
			console.error("Failed to save dependencies:", e);
		} finally {
			dependenciesSaving = false;
		}
	}

	function openDependenciesDialog() {
		loadDependencies();
		activeDialog = "dependencies";
	}

	function serviceNameForId(id: string): string {
		return services.find((s) => s.id === id)?.name ?? id;
	}

	// ── Data queries ───────────────────────────────────────────────────
	const projectQuery = useQuery(() => projectsApi.get(projectId));
	const envQuery = useQuery(() => environmentsApi.list(projectId));
	const appsQuery = useQuery(() => applicationsApi.listByEnv(envId));
	const composeQuery = useQuery(() => composeApi.listByEnv(envId));
	const serversQuery = useQuery(() => serversApi.list());
	const postgresQuery = useQuery(() => postgresApi.listByEnv(envId));
	const mysqlQuery = useQuery(() => mysqlApi.listByEnv(envId));
	const mariadbQuery = useQuery(() => mariadbApi.listByEnv(envId));
	const mongoQuery = useQuery(() => mongoApi.listByEnv(envId));
	const redisQuery = useQuery(() => redisApi.listByEnv(envId));
	const libsqlQuery = useQuery(() => libsqlApi.listByEnv(envId));

	const project = $derived(projectQuery.data as Project | null);
	const env = $derived(
		((envQuery.data as EnvironmentType[] | null) || []).find((e) => e.id === envId),
	);
	const envs = $derived((envQuery.data as EnvironmentType[] | null) || []);

	// ── Service type system ────────────────────────────────────────────
	type ServiceType = "application" | "compose" | "postgres" | "mysql" | "mariadb" | "mongo" | "redis" | "libsql";

	interface Service {
		id: string;
		name: string;
		appName: string;
		description: string | null;
		type: ServiceType;
		status: string;
		serverId: string | null;
		serverName: string | null;
		createdAt: string;
	}

	const SERVICE_TYPE_LABELS: Record<ServiceType, string> = {
		application: "Application",
		compose: "Compose",
		postgres: "PostgreSQL",
		mysql: "MySQL",
		mariadb: "MariaDB",
		mongo: "MongoDB",
		redis: "Redis",
		libsql: "LibSQL",
	};

	const DB_TYPES: { type: DatabaseServiceType; label: string; icon: string }[] = [
		{ type: "postgres", label: "PostgreSQL", icon: "🐘" },
		{ type: "mysql", label: "MySQL", icon: "🐬" },
		{ type: "mariadb", label: "MariaDB", icon: "🦭" },
		{ type: "mongo", label: "MongoDB", icon: "🍃" },
		{ type: "redis", label: "Redis", icon: "🔴" },
		{ type: "libsql", label: "LibSQL", icon: "📄" },
	];

	function dbIcon(type: ServiceType): string {
		switch (type) {
			case "postgres": return "🐘";
			case "mysql": return "🐬";
			case "mariadb": return "🦭";
			case "mongo": return "🍃";
			case "redis": return "🔴";
			case "libsql": return "📄";
			default: return "";
		}
	}

	let services = $derived.by(() => {
		const result: Service[] = [];
		const servers = (serversQuery.data as { id: string; name: string }[] | null) || [];

		function serverName(serverId: string | null): string | null {
			if (!serverId) return null;
			return servers.find((s) => s.id === serverId)?.name || null;
		}

		for (const a of ((appsQuery.data as Application[] | null) || [])) {
			result.push({
				id: a.id,
				name: a.name,
				appName: a.app_name,
				description: a.description,
				type: "application",
				status: a.application_status,
				serverId: a.server_id,
				serverName: serverName(a.server_id),
				createdAt: a.created_at,
			});
		}

		for (const c of ((composeQuery.data as Compose[] | null) || [])) {
			result.push({
				id: c.id,
				name: c.name,
				appName: c.name,
				description: c.description,
				type: "compose",
				status: c.compose_status,
				serverId: null,
				serverName: null,
				createdAt: c.created_at,
			});
		}

		for (const [dbType, query] of [
			["postgres", postgresQuery],
			["mysql", mysqlQuery],
			["mariadb", mariadbQuery],
			["mongo", mongoQuery],
			["redis", redisQuery],
			["libsql", libsqlQuery],
		] as [ServiceType, { data: unknown }][] ) {
			for (const d of ((query.data as DatabaseService[] | null) || [])) {
				result.push({
					id: d.id,
					name: d.name,
					appName: d.app_name,
					description: d.description,
					type: dbType,
					status: d.application_status,
					serverId: d.server_id,
					serverName: serverName(d.server_id),
					createdAt: d.created_at,
				});
			}
		}

		return result;
	});

	let filteredServices = $derived.by(() => {
		let result = services;

		// Search
		if (search) {
			const q = search.toLowerCase();
			result = result.filter(
				(s) =>
					s.name.toLowerCase().includes(q) ||
					(s.description || "").toLowerCase().includes(q),
			);
		}

		// Type filter
		if (typeFilter.length > 0) {
			result = result.filter((s) => typeFilter.includes(s.type));
		}

		// Server filter
		if (serverFilter !== "all") {
			if (serverFilter === "local") {
				result = result.filter((s) => !s.serverId);
			} else {
				result = result.filter((s) => s.serverId === serverFilter);
			}
		}

		// Sort
		result = [...result];
		switch (sortBy) {
			case "newest":
				result.sort((a, b) => new Date(b.createdAt).getTime() - new Date(a.createdAt).getTime());
				break;
			case "oldest":
				result.sort((a, b) => new Date(a.createdAt).getTime() - new Date(b.createdAt).getTime());
				break;
			case "name-asc":
				result.sort((a, b) => a.name.localeCompare(b.name));
				break;
			case "name-desc":
				result.sort((a, b) => b.name.localeCompare(a.name));
				break;
			case "type":
				result.sort((a, b) => a.type.localeCompare(b.type));
				break;
			case "recent":
			default:
				result.sort((a, b) => new Date(b.createdAt).getTime() - new Date(a.createdAt).getTime());
				break;
		}

		return result;
	});

	// ── Selection ──────────────────────────────────────────────────────
	let allSelected = $derived(
		filteredServices.length > 0 && filteredServices.every((s) => selectedIds.has(s.id)),
	);

	function toggleSelectAll() {
		if (allSelected) {
			selectedIds = new Set();
		} else {
			selectedIds = new Set(filteredServices.map((s) => s.id));
		}
	}

	function toggleService(id: string) {
		const next = new Set(selectedIds);
		if (next.has(id)) {
			next.delete(id);
		} else {
			next.add(id);
		}
		selectedIds = next;
	}

	// ── Mutations ──────────────────────────────────────────────────────
	const deleteMut = useMutation(
		async (t: { id: string; type: ServiceType }) => {
			if (t.type === "application") return applicationsApi.delete(t.id);
			if (t.type === "compose") return composeApi.delete(t.id);
			if (t.type in databaseApis) return databaseApis[t.type as DatabaseServiceType].delete(t.id);
			throw new Error(`Unknown service type: ${t.type}`);
		},
		{
			onSuccess: () => {
				appsQuery.refetch();
				composeQuery.refetch();
				postgresQuery.refetch();
				mysqlQuery.refetch();
				mariadbQuery.refetch();
				mongoQuery.refetch();
				redisQuery.refetch();
				libsqlQuery.refetch();
				activeDialog = null;
				deleteTarget = null;
				deleteConfirmInput = "";
			},
		},
	);

	const createAppMut = useMutation(
		(_v: void) =>
			applicationsApi.create({
				name: newAppName,
				project_id: projectId,
				description: newAppDesc || undefined,
			}),
		{
			onSuccess: () => {
				appsQuery.refetch();
				activeDialog = null;
				newAppName = "";
				newAppDesc = "";
				newAppNameError = "";
			},
		},
	);

	const createComposeMut = useMutation(
		(_v: void) =>
			composeApi.create({
				name: newComposeName,
				project_id: projectId,
				description: newComposeDesc || undefined,
				compose_content: newComposeContent || undefined,
			}),
		{
			onSuccess: () => {
				composeQuery.refetch();
				activeDialog = null;
				newComposeName = "";
				newComposeDesc = "";
				newComposeContent = "";
			},
		},
	);

	const createDbMut = useMutation(
		(_v: void) =>
			databaseApis[newDbType].create({
				name: newDbName,
				environment_id: envId,
				description: newDbDesc || undefined,
				database_name: ["postgres", "mysql", "mariadb"].includes(newDbType) ? newDbDbName : undefined,
				database_user: ["postgres", "mysql", "mariadb", "mongo", "libsql"].includes(newDbType) ? newDbUser : undefined,
				database_password: newDbPassword || undefined,
				database_root_password: ["mysql", "mariadb"].includes(newDbType) ? newDbRootPassword : undefined,
			}),
		{
			onSuccess: () => {
				const q = { postgres: postgresQuery, mysql: mysqlQuery, mariadb: mariadbQuery, mongo: mongoQuery, redis: redisQuery, libsql: libsqlQuery }[newDbType];
				q?.refetch();
				activeDialog = null;
				newDbName = "";
				newDbDesc = "";
				newDbDbName = "";
				newDbUser = "";
				newDbPassword = "";
				newDbRootPassword = "";
			},
		},
	);

	// Bulk actions
	const bulkActionMut = useMutation(
		async (params: { action: "start" | "stop" | "deploy"; serviceType: ServiceType; serviceId: string }) => {
			const { action, serviceType, serviceId } = params;
			if (serviceType === "application") {
				return applicationsApi[action](serviceId);
			}
			if (serviceType === "compose") {
				return composeApi[action](serviceId);
			}
			if (serviceType in databaseApis) {
				return databaseApis[serviceType as DatabaseServiceType][action](serviceId);
			}
			throw new Error(`Unknown type: ${serviceType}`);
		},
		{
			onSuccess: () => {
				appsQuery.refetch();
				composeQuery.refetch();
				postgresQuery.refetch();
				mysqlQuery.refetch();
				mariadbQuery.refetch();
				mongoQuery.refetch();
				redisQuery.refetch();
				libsqlQuery.refetch();
			},
		},
	);

	async function handleBulkAction(action: "start" | "stop" | "deploy") {
		const targets = filteredServices.filter((s) => selectedIds.has(s.id));
		for (const t of targets) {
			bulkActionMut.mutate({ action, serviceType: t.type, serviceId: t.id });
		}
		selectedIds = new Set();
		activeDialog = null;
	}

	async function handleBulkDelete() {
		const targets = filteredServices.filter((s) => selectedIds.has(s.id));
		for (const t of targets) {
			await deleteMut.mutate({ id: t.id, type: t.type });
		}
		selectedIds = new Set();
	}

	function handleServiceAction(service: Service, action: "start" | "stop" | "deploy") {
		bulkActionMut.mutate({ action, serviceType: service.type, serviceId: service.id });
	}

	function handleServiceDelete(service: Service) {
		deleteTarget = { id: service.id, type: service.type, name: service.name };
		deleteConfirmInput = "";
		activeDialog = "delete";
	}

	// ── Helpers ────────────────────────────────────────────────────────
	function statusColor(status: string): string {
		switch (status) {
			case "running":
				return "bg-green-500";
			case "idle":
				return "bg-gray-400";
			case "done":
				return "bg-blue-500";
			case "error":
				return "bg-red-500";
			default:
				return "bg-gray-400";
		}
	}

	function statusLabel(status: string): string {
		if (!status) return "Idle";
		return status.charAt(0).toUpperCase() + status.slice(1);
	}

	function navigateToService(service: Service) {
		push(
			`/dashboard/project/${projectId}/environment/${envId}/${service.type}/${service.id}`,
		);
	}

	function formatDate(dateStr: string): string {
		try {
			const d = new Date(dateStr);
			return d.toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" });
		} catch {
			return dateStr;
		}
	}

	function toggleTypeFilter(t: ServiceType) {
		if (typeFilter.includes(t)) {
			typeFilter = typeFilter.filter((x) => x !== t);
		} else {
			typeFilter = [...typeFilter, t];
		}
	}

	let isLoading = $derived(appsQuery.isLoading && composeQuery.isLoading && postgresQuery.isLoading);
</script>

<div class="flex flex-col gap-6">
	<!-- Header with Breadcrumb -->
	<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
		<div class="flex items-center gap-3">
			<Button variant="ghost" size="icon" onclick={() => push("/dashboard/projects")}>
				<ArrowLeft class="size-4" />
			</Button>
			<div>
				<h1 class="text-2xl font-bold tracking-tight">{project?.name || "Project"}</h1>
				<div class="flex items-center gap-2 text-sm text-muted-foreground">
					<DropdownMenu>
						<DropdownMenuTrigger class="hover:text-foreground underline decoration-dashed underline-offset-4">
							{env?.name || "Environment"}
						</DropdownMenuTrigger>
						<DropdownMenuContent>
							{#each envs as e (e.id)}
								<DropdownMenuItem onclick={() => push(`/dashboard/project/${projectId}/environment/${e.id}`)}>
									{e.name}
								</DropdownMenuItem>
							{/each}
						</DropdownMenuContent>
					</DropdownMenu>
				</div>
			</div>
		</div>

		<DropdownMenu>
			<DropdownMenuTrigger>
				<Button>
					<Plus class="mr-2 size-4" />
					Create Service
					<ChevronDown class="ml-2 size-4" />
				</Button>
			</DropdownMenuTrigger>
			<DropdownMenuContent align="end" class="w-[220px]">
				<DropdownMenuItem onclick={() => { newAppName = ""; newAppDesc = ""; newAppNameError = ""; activeDialog = "create-app"; }}>
					<Globe class="mr-2 size-4" />
					Application
				</DropdownMenuItem>
				<DropdownMenuItem onclick={() => { newComposeName = ""; newComposeDesc = ""; newComposeContent = ""; activeDialog = "create-compose"; }}>
					<CircuitBoard class="mr-2 size-4" />
					Compose
				</DropdownMenuItem>
				<DropdownMenuSeparator />
				<DropdownMenuSub>
					<DropdownMenuSubTrigger>
						<Database class="mr-2 size-4" />
						Database
					</DropdownMenuSubTrigger>
					<DropdownMenuSubContent>
						{#each DB_TYPES as db}
							<DropdownMenuItem onclick={() => {
								newDbType = db.type;
								newDbName = "";
								newDbDesc = "";
								newDbDbName = "";
								newDbUser = "";
								newDbPassword = "";
								newDbRootPassword = "";
								activeDialog = "create-db";
							}}>
								<span class="mr-2">{db.icon}</span>
								{db.label}
							</DropdownMenuItem>
						{/each}
					</DropdownMenuSubContent>
				</DropdownMenuSub>
			</DropdownMenuContent>
		</DropdownMenu>
	</div>

	<!-- Toolbar: Selection + Bulk Actions -->
	{#if selectedIds.size > 0}
		<div class="flex items-center gap-3 p-3 rounded-lg border bg-muted/50">
			<CheckSquare class="size-4 text-muted-foreground" />
			<span class="text-sm font-medium">{selectedIds.size} selected</span>
			<div class="flex items-center gap-2 ml-auto">
				<Button size="sm" variant="outline" onclick={() => handleBulkAction("start")}>
					<Play class="mr-1 size-3" /> Start
				</Button>
				<Button size="sm" variant="outline" onclick={() => handleBulkAction("deploy")}>
					<Rocket class="mr-1 size-3" /> Deploy
				</Button>
				<Button size="sm" variant="outline" onclick={() => handleBulkAction("stop")}>
					<Square class="mr-1 size-3" /> Stop
				</Button>
				<Button size="sm" variant="destructive" onclick={() => { deleteConfirmInput = ""; activeDialog = "delete-bulk"; }}>
					<Trash2 class="mr-1 size-3" /> Delete
				</Button>
			</div>
		</div>
	{/if}

	<!-- Filter Bar -->
	<div class="flex flex-wrap items-center gap-3">
		<div class="flex items-center gap-2">
			<input
				type="checkbox"
				checked={allSelected}
				onchange={toggleSelectAll}
				class="size-4 rounded border-border"
			/>
			<span class="text-sm text-muted-foreground">
				{filteredServices.length} service{filteredServices.length !== 1 ? "s" : ""}
			</span>
		</div>

		<div class="relative flex-1 max-w-xs">
			<Search class="absolute left-3 top-1/2 -translate-y-1/2 size-4 text-muted-foreground" />
			<Input
				placeholder="Search services..."
				class="pl-9"
				bind:value={search}
			/>
		</div>

			<DropdownMenu>
				<DropdownMenuTrigger>
					<Button variant="outline" size="sm">
						<SortAsc class="mr-1 size-3" />
						Sort by
						<ChevronDown class="ml-1 size-3" />
					</Button>
				</DropdownMenuTrigger>
				<DropdownMenuContent align="end">
					<DropdownMenuItem onclick={() => (sortBy = "newest")}>Newest first</DropdownMenuItem>
					<DropdownMenuItem onclick={() => (sortBy = "oldest")}>Oldest first</DropdownMenuItem>
					<DropdownMenuItem onclick={() => (sortBy = "name-asc")}>Name (A-Z)</DropdownMenuItem>
					<DropdownMenuItem onclick={() => (sortBy = "name-desc")}>Name (Z-A)</DropdownMenuItem>
					<DropdownMenuItem onclick={() => (sortBy = "type")}>Type</DropdownMenuItem>
				</DropdownMenuContent>
			</DropdownMenu>

		<DropdownMenu>
			<DropdownMenuTrigger>
				<Button variant="outline" size="sm">
					{#if typeFilter.length === 0}
						All types
					{:else}
						{typeFilter.length} type{typeFilter.length > 1 ? "s" : ""}
					{/if}
					<ChevronDown class="ml-1 size-3" />
				</Button>
			</DropdownMenuTrigger>
			<DropdownMenuContent align="end" class="w-[180px]">
				<DropdownMenuLabel>Filter by type</DropdownMenuLabel>
				<DropdownMenuSeparator />
				{#each Object.entries(SERVICE_TYPE_LABELS) as [key, label] (key)}
					<DropdownMenuItem
						onclick={() => toggleTypeFilter(key as ServiceType)}
						class="flex items-center gap-2"
					>
						<input
							type="checkbox"
							checked={typeFilter.includes(key as ServiceType)}
							readonly
							class="size-3.5 rounded"
						/>
						{#if dbIcon(key as ServiceType)}
							<span>{dbIcon(key as ServiceType)}</span>
						{:else if key === "application"}
							<Globe class="size-3.5" />
						{:else}
							<CircuitBoard class="size-3.5" />
						{/if}
						{label}
					</DropdownMenuItem>
				{/each}
			</DropdownMenuContent>
		</DropdownMenu>

		{#if ((serversQuery.data as { id: string; name: string }[] | null) || []).length > 0}
				<DropdownMenu>
					<DropdownMenuTrigger>
						<Button variant="outline" size="sm">
							<Server class="mr-1 size-3" />
							All servers
							<ChevronDown class="ml-1 size-3" />
						</Button>
					</DropdownMenuTrigger>
					<DropdownMenuContent align="end">
						<DropdownMenuItem onclick={() => (serverFilter = "all")}>All servers</DropdownMenuItem>
						<DropdownMenuItem onclick={() => (serverFilter = "local")}>Local server</DropdownMenuItem>
						{#each ((serversQuery.data as { id: string; name: string }[] | null) || []) as server (server.id)}
							<DropdownMenuItem onclick={() => (serverFilter = server.id)}>{server.name}</DropdownMenuItem>
						{/each}
					</DropdownMenuContent>
				</DropdownMenu>
		{/if}
	</div>

	<!-- Services Grid -->
	{#if isLoading}
		<div class="grid grid-cols-1 lg:grid-cols-2 xl:grid-cols-3 gap-5">
			{#each Array(3) as _}
				<Card>
					<CardHeader>
						<div class="h-5 w-32 animate-pulse rounded bg-muted"></div>
						<div class="h-4 w-48 animate-pulse rounded bg-muted"></div>
					</CardHeader>
				</Card>
			{/each}
		</div>
	{:else if filteredServices.length === 0 && services.length === 0}
		<div class="flex flex-col items-center justify-center py-16 text-center">
			<Folder class="size-12 text-muted-foreground mb-4" />
			<h3 class="text-lg font-semibold">No services yet</h3>
			<p class="text-sm text-muted-foreground mt-1">
				Create your first service to get started.
			</p>
			<Button class="mt-4" onclick={() => { newAppName = ""; newAppDesc = ""; activeDialog = "create-app"; }}>
				<Plus class="mr-2 size-4" />
				Create Application
			</Button>
		</div>
	{:else if filteredServices.length === 0}
		<div class="flex flex-col items-center justify-center py-16 text-center">
			<Search class="size-12 text-muted-foreground mb-4" />
			<h3 class="text-lg font-semibold">No services found</h3>
			<p class="text-sm text-muted-foreground mt-1">
				Try adjusting your filters or search query.
			</p>
		</div>
	{:else}
		<div class="grid grid-cols-1 lg:grid-cols-2 xl:grid-cols-3 gap-5">
			{#each filteredServices as service (service.id)}
				<Card
					class="group relative cursor-pointer bg-transparent transition-colors hover:bg-border"
					onclick={() => navigateToService(service)}
				>
					<CardHeader class="flex flex-row items-start justify-between space-y-0">
						<div class="flex items-start gap-3 flex-1 min-w-0">
							<!-- Checkbox (visible on hover or when selected) -->
							<input
								type="checkbox"
								checked={selectedIds.has(service.id)}
								onclick={(e: Event) => { e.stopPropagation(); toggleService(service.id); }}
								class="size-4 mt-0.5 rounded border-border opacity-0 group-hover:opacity-100 {selectedIds.has(service.id) ? '!opacity-100' : ''} transition-opacity"
							/>
							<!-- Service type icon -->
							<div class="mt-0.5">
								{#if service.type === "application"}
									<Globe class="size-5 text-muted-foreground" />
								{:else if service.type === "compose"}
									<CircuitBoard class="size-5 text-muted-foreground" />
								{:else}
									<span class="text-lg leading-none">{dbIcon(service.type)}</span>
								{/if}
							</div>
							<div class="flex-1 min-w-0">
								<CardTitle class="text-base truncate">{service.name}</CardTitle>
								{#if service.description}
									<CardDescription class="mt-1 truncate">{service.description}</CardDescription>
								{/if}
								{#if service.serverName}
									<div class="flex items-center gap-1 mt-1">
										<Server class="size-3 text-muted-foreground" />
										<span class="text-xs text-muted-foreground">{service.serverName}</span>
									</div>
								{/if}
							</div>
						</div>
						<div class="flex items-center gap-2 ml-2">
							<span class="flex items-center gap-1.5">
								<span class="size-2 rounded-full {statusColor(service.status)}"></span>
								<span class="text-xs text-muted-foreground">{statusLabel(service.status)}</span>
							</span>
							<DropdownMenu>
								<DropdownMenuTrigger onclick={(e: Event) => e.stopPropagation()}>
									<Button
										variant="ghost"
										size="icon"
										class="size-8 opacity-0 group-hover:opacity-100 transition-opacity"
									>
										<MoreVertical class="size-4" />
									</Button>
								</DropdownMenuTrigger>
								<DropdownMenuContent align="end">
									<DropdownMenuItem onclick={() => navigateToService(service)}>
										<Pencil class="mr-2 size-4" />
										View Details
									</DropdownMenuItem>
									<DropdownMenuSeparator />
									<DropdownMenuItem onclick={() => handleServiceAction(service, "start")}>
										<Play class="mr-2 size-4" />
										Start
									</DropdownMenuItem>
									<DropdownMenuItem onclick={() => handleServiceAction(service, "deploy")}>
										<Rocket class="mr-2 size-4" />
										Deploy
									</DropdownMenuItem>
									<DropdownMenuItem onclick={() => handleServiceAction(service, "stop")}>
										<Square class="mr-2 size-4" />
										Stop
									</DropdownMenuItem>
									<DropdownMenuSeparator />
									<DropdownMenuItem
										class="text-destructive"
										onclick={() => handleServiceDelete(service)}
									>
										<Trash2 class="mr-2 size-4" />
										Delete
									</DropdownMenuItem>
								</DropdownMenuContent>
							</DropdownMenu>
						</div>
					</CardHeader>
					<CardFooter class="flex items-center justify-between text-xs text-muted-foreground pt-2">
						<Badge variant="secondary">
							{SERVICE_TYPE_LABELS[service.type]}
						</Badge>
						<span>{formatDate(service.createdAt)}</span>
					</CardFooter>
				</Card>
			{/each}
		</div>
	{/if}
</div>

<!-- Create Application Dialog -->
<Dialog open={activeDialog === "create-app"} onOpenChange={(v: boolean) => { if (!v) activeDialog = null; }}>
	<DialogContent class="sm:max-w-lg">
		<DialogHeader>
			<DialogTitle>Create Application</DialogTitle>
			<DialogDescription>Add a new application service to this environment.</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-4 py-4">
			<div class="flex flex-col gap-2">
				<Label for="app-name">Name</Label>
				<Input
					id="app-name"
					placeholder="my-application"
					bind:value={newAppName}
				/>
				{#if newAppNameError}
					<p class="text-sm text-destructive">{newAppNameError}</p>
				{/if}
			</div>
			<div class="flex flex-col gap-2">
				<Label for="app-desc">Description</Label>
				<Textarea
					id="app-desc"
					placeholder="Optional description..."
					bind:value={newAppDesc}
					rows={3}
				/>
			</div>
		</div>
		<DialogFooter>
			<Button variant="outline" onclick={() => (activeDialog = null)}>Cancel</Button>
			<Button
				onclick={() => {
					if (!newAppName.trim()) {
						newAppNameError = "Name is required";
						return;
					}
					createAppMut.mutate();
				}}
				disabled={createAppMut.isPending}
			>
				{createAppMut.isPending ? "Creating..." : "Create Application"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Create Compose Dialog -->
<Dialog open={activeDialog === "create-compose"} onOpenChange={(v: boolean) => { if (!v) activeDialog = null; }}>
	<DialogContent class="sm:max-w-xl">
		<DialogHeader>
			<DialogTitle>Create Compose</DialogTitle>
			<DialogDescription>Add a new Docker Compose service to this environment.</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-4 py-4">
			<div class="flex flex-col gap-2">
				<Label for="compose-name">Name</Label>
				<Input
					id="compose-name"
					placeholder="my-compose"
					bind:value={newComposeName}
				/>
			</div>
			<div class="flex flex-col gap-2">
				<Label for="compose-desc">Description</Label>
				<Textarea
					id="compose-desc"
					placeholder="Optional description..."
					bind:value={newComposeDesc}
					rows={2}
				/>
			</div>
			<div class="flex flex-col gap-2">
				<Label for="compose-content">Docker Compose Content</Label>
				<Textarea
					id="compose-content"
					placeholder='version: "3.8"\nservices:\n  web:\n    image: nginx'
					bind:value={newComposeContent}
					rows={8}
					class="font-mono text-sm"
				/>
			</div>
		</div>
		<DialogFooter>
			<Button variant="outline" onclick={() => (activeDialog = null)}>Cancel</Button>
			<Button
				onclick={() => {
					if (!newComposeName.trim()) return;
					createComposeMut.mutate();
				}}
				disabled={createComposeMut.isPending}
			>
				{createComposeMut.isPending ? "Creating..." : "Create Compose"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Create Database Dialog -->
<Dialog open={activeDialog === "create-db"} onOpenChange={(v: boolean) => { if (!v) activeDialog = null; }}>
	<DialogContent class="sm:max-w-lg">
		<DialogHeader>
			<DialogTitle>Create {DB_TYPES.find((d) => d.type === newDbType)?.label || "Database"}</DialogTitle>
			<DialogDescription>Add a new managed database service.</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-4 py-4">
			<div class="flex flex-col gap-2">
				<Label for="db-name">Name</Label>
				<Input id="db-name" placeholder="my-database" bind:value={newDbName} />
			</div>
			<div class="flex flex-col gap-2">
				<Label for="db-desc">Description</Label>
				<Input id="db-desc" placeholder="Optional description" bind:value={newDbDesc} />
			</div>
			{#if ["postgres", "mysql", "mariadb"].includes(newDbType)}
				<div class="flex flex-col gap-2">
					<Label for="db-dbname">Database Name</Label>
					<Input id="db-dbname" placeholder="mydb" bind:value={newDbDbName} />
				</div>
			{/if}
			{#if ["postgres", "mysql", "mariadb", "mongo", "libsql"].includes(newDbType)}
				<div class="flex flex-col gap-2">
					<Label for="db-user">Username</Label>
					<Input id="db-user" placeholder={newDbType === "postgres" ? "postgres" : "admin"} bind:value={newDbUser} />
				</div>
			{/if}
			<div class="flex flex-col gap-2">
				<Label for="db-pass">Password</Label>
				<Input id="db-pass" type="password" placeholder="Secure password" bind:value={newDbPassword} />
			</div>
			{#if ["mysql", "mariadb"].includes(newDbType)}
				<div class="flex flex-col gap-2">
					<Label for="db-root-pass">Root Password</Label>
					<Input id="db-root-pass" type="password" placeholder="Root password" bind:value={newDbRootPassword} />
				</div>
			{/if}
		</div>
		<DialogFooter>
			<Button variant="outline" onclick={() => (activeDialog = null)}>Cancel</Button>
			<Button
				onclick={() => {
					if (!newDbName.trim()) return;
					createDbMut.mutate();
				}}
				disabled={createDbMut.isPending}
			>
				{createDbMut.isPending ? "Creating..." : "Create Database"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Single Delete Dialog -->
<Dialog open={activeDialog === "delete"} onOpenChange={(v: boolean) => { if (!v) { activeDialog = null; deleteTarget = null; } }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Delete Service</DialogTitle>
			<DialogDescription>
				Type <strong>{deleteTarget?.name}</strong> to confirm deletion. This action cannot be undone.
			</DialogDescription>
		</DialogHeader>
		<div class="py-4">
			<Input
				placeholder={`Type "${deleteTarget?.name}" to confirm`}
				bind:value={deleteConfirmInput}
			/>
		</div>
		<DialogFooter>
			<Button variant="outline" onclick={() => { activeDialog = null; deleteTarget = null; }}>Cancel</Button>
			<Button
				variant="destructive"
				onclick={() => {
					if (deleteTarget && deleteConfirmInput === deleteTarget.name) {
						deleteMut.mutate(deleteTarget);
					}
				}}
				disabled={deleteMut.isPending || deleteConfirmInput !== deleteTarget?.name}
			>
				{deleteMut.isPending ? "Deleting..." : "Delete"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Bulk Delete Dialog -->
<Dialog open={activeDialog === "delete-bulk"} onOpenChange={(v: boolean) => { if (!v) activeDialog = null; }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Delete {selectedIds.size} Service{selectedIds.size > 1 ? "s" : ""}</DialogTitle>
			<DialogDescription>
				Are you sure you want to delete {selectedIds.size} service{selectedIds.size > 1 ? "s" : ""}? This action cannot be undone.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<Button variant="outline" onclick={() => (activeDialog = null)}>Cancel</Button>
			<Button
				variant="destructive"
				onclick={() => handleBulkDelete()}
				disabled={deleteMut.isPending}
			>
				{deleteMut.isPending ? "Deleting..." : "Delete All"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
