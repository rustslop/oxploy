<script lang="ts">
	import { tick } from "svelte";
	import { push } from "svelte-spa-router";
	import {
		applicationsApi,
		composeApi,
		databaseApi,
		domainsApi,
		enginesApi,
		environmentsApi,
		projectsApi,
		serversApi,
	} from "$lib/api/client";
	import { search } from "$lib/stores/search.svelte";
	import { navItems } from "$lib/nav";
	import {
		CommandDialog,
		CommandEmpty,
		CommandGroup,
		CommandInput,
		CommandItem,
		CommandList,
		CommandSeparator,
	} from "$lib/components/ui/command";
	import { Database, Earth, Folder, Globe, Layers, Server } from "lucide-svelte";

	// The global search (UI-020): the pages of the sidebar, and the resources the panel has, by
	// name. They are read when the search opens; a listing the reader may not read is left out.
	type Icon = typeof Folder;
	type Entry = { id: string; label: string; hint: string; href: string; icon: Icon };
	type Kind = "projects" | "applications" | "composes" | "databases" | "servers" | "domains";
	type Resources = Record<Kind, Entry[]>;
	const NONE: Resources = { projects: [], applications: [], composes: [], databases: [], servers: [], domains: [] };
	const TITLES: Record<Kind, string> = {
		projects: "Projects",
		applications: "Applications",
		composes: "Composes",
		databases: "Databases",
		servers: "Servers",
		domains: "Domains",
	};
	const SHOWN = 8;

	let query = $state("");
	let selectedIndex = $state(0);
	let input: HTMLElement | null = $state(null);
	let loading = $state(false);
	let resources = $state<Resources>(NONE);

	$effect(() => {
		function handleKeydown(e: KeyboardEvent) {
			if ((e.metaKey || e.ctrlKey) && e.key === "k") {
				e.preventDefault();
				search.open = !search.open;
			}
		}
		window.addEventListener("keydown", handleKeydown);
		return () => window.removeEventListener("keydown", handleKeydown);
	});

	$effect(() => {
		if (!search.open) return;
		query = "";
		selectedIndex = 0;
		void load();
		void tick().then(() => input?.focus());
	});

	async function load() {
		loading = true;
		const quiet = <T,>(read: Promise<T[]>) => read.catch((): T[] => []);
		try {
			const [projects, applications, composes, servers, domains, engines] = await Promise.all([
				quiet(projectsApi.list()),
				quiet(applicationsApi.list()),
				quiet(composeApi.list()),
				quiet(serversApi.list()),
				quiet(domainsApi.list()),
				quiet(enginesApi.list()),
			]);
			const [environments, databases] = await Promise.all([
				Promise.all(projects.map((project) => quiet(environmentsApi.list(project.id)))),
				Promise.all(engines.map((engine) => quiet(databaseApi(engine.slug).list()))),
			]);
			// An application, a compose or a database names its environment and not its project, so
			// the project is read through the environments of each project.
			const projectOf = new Map(
				projects.flatMap((project, at) => environments[at].map((env) => [env.id, project] as const)),
			);
			const service = (kind: string, id: string, name: string, envId: string, icon: Icon): Entry => {
				const project = projectOf.get(envId);
				return {
					id: `${kind}:${id}`,
					label: name,
					hint: project ? project.name : "Project not found",
					href: project
						? `/dashboard/project/${project.id}/environment/${envId}/${kind}/${id}`
						: "/dashboard/projects",
					icon,
				};
			};
			resources = {
				projects: projects.map((project, at) => {
					const envId = environments[at][0]?.id;
					return {
						id: project.id,
						label: project.name,
						hint: "Project",
						href: envId ? `/dashboard/project/${project.id}/environment/${envId}` : "/dashboard/projects",
						icon: Folder,
					};
				}),
				applications: applications.map((app) => service("application", app.id, app.name, app.environment_id, Globe)),
				composes: composes.map((compose) => service("compose", compose.id, compose.name, compose.environment_id, Layers)),
				databases: databases.flatMap((list, at) =>
					list.map((db) => service(engines[at].slug, db.id, db.name, db.environment_id, Database)),
				),
				servers: servers.map((server) => ({
					id: server.id,
					label: server.name,
					hint: `Server, ${server.ip_address}`,
					href: "/dashboard/settings/servers",
					icon: Server,
				})),
				domains: domains.map((domain) => ({
					id: domain.id,
					label: domain.host,
					hint: `Domain on port ${domain.port}`,
					href: "/dashboard/overview",
					icon: Earth,
				})),
			};
		} finally {
			loading = false;
		}
	}

	/** The groups with a result, each with where its first entry stands among all the results. */
	let groups = $derived.by(() => {
		const needle = query.trim().toLowerCase();
		if (!needle) return [];
		const match = (entry: Entry) =>
			entry.label.toLowerCase().includes(needle) || entry.hint.toLowerCase().includes(needle);
		const pages: Entry[] = navItems.map((item) => ({
			id: item.url,
			label: item.title,
			hint: "Page",
			href: item.url,
			icon: item.icon,
		}));
		const found = [["Pages", pages] as const, ...(Object.keys(TITLES) as Kind[]).map((kind) => [TITLES[kind], resources[kind]] as const)]
			.map(([title, entries]) => ({ title, entries: entries.filter(match).slice(0, SHOWN) }))
			.filter((group) => group.entries.length > 0);
		let offset = 0;
		return found.map((group) => {
			const placed = { ...group, offset };
			offset += group.entries.length;
			return placed;
		});
	});
	let items = $derived(groups.flatMap((group) => group.entries));
	let selection = $derived(Math.min(selectedIndex, Math.max(items.length - 1, 0)));

	function navigate(href: string) {
		search.open = false;
		push(href);
	}

	function handleDialogKeydown(e: KeyboardEvent) {
		if (e.key === "ArrowDown") {
			e.preventDefault();
			selectedIndex = Math.min(selection + 1, Math.max(items.length - 1, 0));
		} else if (e.key === "ArrowUp") {
			e.preventDefault();
			selectedIndex = Math.max(selection - 1, 0);
		} else if (e.key === "Enter") {
			e.preventDefault();
			if (items[selection]) navigate(items[selection].href);
		}
	}
</script>

<CommandDialog bind:open={search.open} onOpenChange={(value: boolean) => (search.open = value)}>
	<div>
		<CommandInput
			bind:ref={input}
			bind:value={query}
			placeholder="Search pages, projects, applications, servers…"
			onkeydown={handleDialogKeydown}
		/>

		<CommandList>
			{#if query.trim() && items.length === 0}
				<CommandEmpty>{loading ? "Reading the resources…" : "No results found."}</CommandEmpty>
			{/if}

			{#each groups as group, at (group.title)}
				{#if at > 0}
					<CommandSeparator />
				{/if}
				<CommandGroup heading={group.title}>
					{#each group.entries as entry, i (entry.id)}
						{@const idx = group.offset + i}
						<CommandItem
							selected={selection === idx}
							onclick={() => navigate(entry.href)}
							onmouseenter={() => (selectedIndex = idx)}
						>
							{@const Icon = entry.icon}
							<Icon class="size-4 text-muted-foreground" />
							<div class="flex flex-col">
								<span>{entry.label}</span>
								<span class="text-xs text-muted-foreground">{entry.hint}</span>
							</div>
						</CommandItem>
					{/each}
				</CommandGroup>
			{/each}
		</CommandList>
	</div>
</CommandDialog>
