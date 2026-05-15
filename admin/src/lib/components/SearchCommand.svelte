<script lang="ts">
	import { push } from "svelte-spa-router";
	import { useQuery } from "$lib/api/use-query.svelte";
	import {
		projectsApi,
		applicationsApi,
		composeApi,
		environmentsApi,
		postgresApi,
		mysqlApi,
		mariadbApi,
		mongoApi,
		redisApi,
		libsqlApi,
		type Project,
		type Environment as EnvironmentType,
		type Application,
		type Compose,
		type DatabaseService,
		type DatabaseServiceType,
	} from "$lib/api/client";
	import {
		CommandDialog,
		CommandInput,
		CommandList,
		CommandEmpty,
		CommandGroup,
		CommandItem,
		CommandSeparator,
	} from "$lib/components/ui/command";
	import {
		House,
		Rocket,
		BarChart3,
		Blocks,
		Settings,
		Folder,
		Globe,
		Database,
		Layers,
	} from "lucide-svelte";

	// ── Dialog state ──────────────────────────────────────────────────
	let open = $state(false);
	let query = $state("");
	let selectedIndex = $state(0);

	// ── Keyboard shortcut ─────────────────────────────────────────────
	$effect(() => {
		function handleKeydown(e: KeyboardEvent) {
			if ((e.metaKey || e.ctrlKey) && e.key === "k") {
				e.preventDefault();
				open = !open;
				if (open) {
					query = "";
					selectedIndex = 0;
				}
			}
		}
		window.addEventListener("keydown", handleKeydown);
		return () => window.removeEventListener("keydown", handleKeydown);
	});

	// ── Data fetching ─────────────────────────────────────────────────
	const projectsQuery = useQuery(() => projectsApi.list());
	const applicationsQuery = useQuery(() => applicationsApi.list());
	const composeQuery = useQuery(() => composeApi.list());
	const environmentsQuery = useQuery(() => {
		// We need environments for all projects to build service paths
		return projectsApi.list().then(async (projects) => {
			const allEnvs: EnvironmentType[] = [];
			for (const project of projects) {
				const envs = await environmentsApi.list(project.id);
				allEnvs.push(...envs);
			}
			return allEnvs;
		});
	});
	const postgresQuery = useQuery(() => postgresApi.list());
	const mysqlQuery = useQuery(() => mysqlApi.list());
	const mariadbQuery = useQuery(() => mariadbApi.list());
	const mongoQuery = useQuery(() => mongoApi.list());
	const redisQuery = useQuery(() => redisApi.list());
	const libsqlQuery = useQuery(() => libsqlApi.list());

	// ── Navigation items ──────────────────────────────────────────────
	const navItems = [
		{ label: "Dashboard", href: "/dashboard", icon: House },
		{ label: "Projects", href: "/dashboard/projects", icon: Folder },
		{ label: "Deployments", href: "/dashboard/deployments", icon: Rocket },
		{ label: "Monitoring", href: "/dashboard/monitoring", icon: BarChart3 },
		{ label: "Docker", href: "/dashboard/docker", icon: Blocks },
		{ label: "Settings", href: "/dashboard/settings/profile", icon: Settings },
	];

	// ── Build service list from API data ──────────────────────────────
	interface ServiceEntry {
		id: string;
		name: string;
		type: "application" | "compose" | DatabaseServiceType;
		projectId: string | null;
		envId: string | null;
		projectName: string;
		envName: string;
		href: string;
		icon: typeof Globe;
	}

	let allServices = $derived.by(() => {
		const services: ServiceEntry[] = [];
		const projects = (projectsQuery.data as Project[] | null) || [];
		const envs = (environmentsQuery.data as EnvironmentType[] | null) || [];
		const apps = (applicationsQuery.data as Application[] | null) || [];
		const composes = (composeQuery.data as Compose[] | null) || [];

		function envName(envId: string | null): string {
			if (!envId) return "";
			return envs.find((e) => e.id === envId)?.name || "";
		}

		function projectName(projectId: string | null): string {
			if (!projectId) return "";
			return projects.find((p) => p.id === projectId)?.name || "";
		}

		// Applications
		for (const app of apps) {
			services.push({
				id: app.id,
				name: app.name,
				type: "application",
				projectId: null,
				envId: app.environment_id,
				projectName: "",
				envName: envName(app.environment_id),
				href: `/dashboard/project/_/environment/${app.environment_id}/application/${app.id}`,
				icon: Globe,
			});
		}

		// Compose
		for (const c of composes) {
			services.push({
				id: c.id,
				name: c.name,
				type: "compose",
				projectId: null,
				envId: c.environment_id,
				projectName: "",
				envName: envName(c.environment_id),
				href: `/dashboard/project/_/environment/${c.environment_id}/compose/${c.id}`,
				icon: Layers,
			});
		}

		// Databases
		const dbTypes: { type: DatabaseServiceType; icon: typeof Database }[] = [
			{ type: "postgres", icon: Database },
			{ type: "mysql", icon: Database },
			{ type: "mariadb", icon: Database },
			{ type: "mongo", icon: Database },
			{ type: "redis", icon: Database },
			{ type: "libsql", icon: Database },
		];

		const dbQueries: Record<DatabaseServiceType, { data: unknown }> = {
			postgres: postgresQuery,
			mysql: mysqlQuery,
			mariadb: mariadbQuery,
			mongo: mongoQuery,
			redis: redisQuery,
			libsql: libsqlQuery,
		};

		for (const { type, icon } of dbTypes) {
			const list = (dbQueries[type].data as DatabaseService[] | null) || [];
			for (const db of list) {
				services.push({
					id: db.id,
					name: db.name,
					type,
					projectId: null,
					envId: db.environment_id,
					projectName: "",
					envName: envName(db.environment_id),
					href: `/dashboard/project/_/environment/${db.environment_id}/${type}/${db.id}`,
					icon,
				});
			}
		}

		// Enrich with project info from environments
		const envProjectMap = new Map<string, string>();
		for (const env of envs) {
			envProjectMap.set(env.id, env.project_id);
		}
		for (const svc of services) {
			if (svc.envId) {
				const pid = envProjectMap.get(svc.envId);
				svc.projectId = pid || null;
				svc.projectName = pid ? projectName(pid) : "";
			}
		}

		return services;
	});

	// ── Filtering ─────────────────────────────────────────────────────
	function fuzzyMatch(text: string, query: string): boolean {
		const t = text.toLowerCase();
		const q = query.toLowerCase().trim();
		if (!q) return true;
		// Simple includes check (case-insensitive)
		return t.includes(q);
	}

	let filteredNavItems = $derived(
		query ? navItems.filter((item) => fuzzyMatch(item.label, query)) : navItems,
	);

	let filteredProjects = $derived(
		query
			? ((projectsQuery.data as Project[] | null) || []).filter((p) =>
					fuzzyMatch(p.name, query),
				)
			: ((projectsQuery.data as Project[] | null) || []),
	);

	let filteredServices = $derived(
		query
			? allServices.filter(
					(s) =>
						fuzzyMatch(s.name, query) ||
						fuzzyMatch(s.projectName, query) ||
						fuzzyMatch(s.envName, query) ||
						fuzzyMatch(s.type, query),
				)
			: allServices,
	);

	let hasAnyResults = $derived(
		filteredNavItems.length > 0 ||
			filteredProjects.length > 0 ||
			filteredServices.length > 0,
	);

	// ── Keyboard navigation within the dialog ─────────────────────────
	function handleDialogKeydown(e: KeyboardEvent) {
		const totalItems =
			filteredNavItems.length + filteredProjects.length + filteredServices.length;

		if (e.key === "ArrowDown") {
			e.preventDefault();
			selectedIndex = (selectedIndex + 1) % totalItems;
		} else if (e.key === "ArrowUp") {
			e.preventDefault();
			selectedIndex = (selectedIndex - 1 + totalItems) % totalItems;
		} else if (e.key === "Enter") {
			e.preventDefault();
			activateItem(selectedIndex);
		}
	}

	function activateItem(index: number) {
		const navOffset = filteredNavItems.length;
		const projOffset = navOffset + filteredProjects.length;

		if (index < navOffset) {
			navigate(filteredNavItems[index].href);
		} else if (index < projOffset) {
			const proj = filteredProjects[index - navOffset];
			navigateToProject(proj);
		} else {
			const svc = filteredServices[index - projOffset];
			if (svc) navigate(svc.href);
		}
	}

	function navigate(href: string) {
		open = false;
		query = "";
		selectedIndex = 0;
		push(href);
	}

	function navigateToProject(project: Project) {
		const envs = (environmentsQuery.data as EnvironmentType[] | null) || [];
		const firstEnv = envs.find((e) => e.project_id === project.id);
		if (firstEnv) {
			navigate(`/dashboard/project/${project.id}/environment/${firstEnv.id}`);
		} else {
			navigate("/dashboard/projects");
		}
	}

	function serviceSubtitle(svc: ServiceEntry): string {
		const parts = [svc.projectName, svc.envName, svc.name].filter(Boolean);
		return parts.join(" / ");
	}

	function serviceTypeLabel(type: string): string {
		switch (type) {
			case "application":
				return "Application";
			case "compose":
				return "Compose";
			case "postgres":
				return "PostgreSQL";
			case "mysql":
				return "MySQL";
			case "mariadb":
				return "MariaDB";
			case "mongo":
				return "MongoDB";
			case "redis":
				return "Redis";
			case "libsql":
				return "LibSQL";
			default:
				return type;
		}
	}
</script>

<!--
	SearchCommand
	Command palette accessible via Ctrl+K / Cmd+K. Shows navigation links,
	projects, and services in a searchable dialog.
-->
<CommandDialog {open} onOpenChange={(v: boolean) => { open = v; if (v) { query = ""; selectedIndex = 0; } }}>
	<div onkeydown={handleDialogKeydown}>
		<CommandInput bind:value={query} placeholder="Search projects, services, or navigate..." />

		<CommandList>
			{#if !hasAnyResults}
				<CommandEmpty>No results found.</CommandEmpty>
			{/if}

			{#if filteredNavItems.length > 0}
				<CommandGroup heading="Navigation">
					{#each filteredNavItems as item, i}
						{@const isSelected = selectedIndex === i}
						<CommandItem
							selected={isSelected}
							onclick={() => navigate(item.href)}
							onmouseenter={() => (selectedIndex = i)}
						>
							{@const Icon = item.icon}
							<Icon class="size-4 text-muted-foreground" />
							<span>{item.label}</span>
						</CommandItem>
					{/each}
				</CommandGroup>
			{/if}

			{#if filteredProjects.length > 0}
				{#if filteredNavItems.length > 0}
					<CommandSeparator />
				{/if}
				<CommandGroup heading="Projects">
					{#each filteredProjects as project, i}
						{@const idx = filteredNavItems.length + i}
						{@const isSelected = selectedIndex === idx}
						<CommandItem
							selected={isSelected}
							onclick={() => navigateToProject(project)}
							onmouseenter={() => (selectedIndex = idx)}
						>
							<Folder class="size-4 text-muted-foreground" />
							<div class="flex flex-col">
								<span>{project.name}</span>
								{#if project.description}
									<span class="text-xs text-muted-foreground">{project.description}</span>
								{/if}
							</div>
						</CommandItem>
					{/each}
				</CommandGroup>
			{/if}

			{#if filteredServices.length > 0}
				{#if filteredNavItems.length > 0 || filteredProjects.length > 0}
					<CommandSeparator />
				{/if}
				<CommandGroup heading="Services">
					{#each filteredServices as service, i}
						{@const idx = filteredNavItems.length + filteredProjects.length + i}
						{@const isSelected = selectedIndex === idx}
						<CommandItem
							selected={isSelected}
							onclick={() => navigate(service.href)}
							onmouseenter={() => (selectedIndex = idx)}
						>
							{@const SvcIcon = service.icon}
							<SvcIcon class="size-4 text-muted-foreground" />
							<div class="flex flex-col gap-0.5">
								<span>{service.name}</span>
								<span class="text-xs text-muted-foreground">
									{serviceSubtitle(service)}
									<span class="ml-1 text-muted-foreground/70">
										{serviceTypeLabel(service.type)}
									</span>
								</span>
							</div>
						</CommandItem>
					{/each}
				</CommandGroup>
			{/if}
		</CommandList>
	</div>
</CommandDialog>
