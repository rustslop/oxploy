<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import {
		Boxes, Globe, Rocket, Search, Server, LayoutGrid,
	} from "lucide-svelte";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import {
		Tabs, TabsContent, TabsList, TabsTrigger,
	} from "$lib/components/ui/tabs";
	import { link } from "svelte-spa-router";
	import { Button } from "$lib/components/ui/button";
	import { deploymentsApi, backupApi, overviewApi } from "$lib/api/client";
	import {
		domainServiceHref, environmentHref, filterServices, noFilter, paginate, serviceHref,
	} from "$lib/overview-services";

	let tab = $state("services");
	let filter = $state({ ...noFilter });
	let page = $state(1);

	const serviceList = useQuery(() => overviewApi.services(), 15_000);
	const backups = useQuery(() => backupApi.list());
	const domains = useQuery(() => overviewApi.domains());
	const deployments = useQuery(() => deploymentsApi.list());
	const stats = useQuery(() => overviewApi.stats(), 15_000);

	const typeLabels: Record<string, string> = {
		application: "Application",
		compose: "Compose",
		postgres: "PostgreSQL",
		mariadb: "MariaDB",
		mongo: "MongoDB",
		mysql: "MySQL",
		redis: "Redis",
		libsql: "LibSQL",
	};

	const typeBadges: Record<string, string> = {
		application: "bg-blue-100 text-blue-700",
		compose: "bg-purple-100 text-purple-700",
		postgres: "bg-indigo-100 text-indigo-700",
		mariadb: "bg-orange-100 text-orange-700",
		mongo: "bg-emerald-100 text-emerald-700",
		mysql: "bg-sky-100 text-sky-700",
		redis: "bg-red-100 text-red-700",
		libsql: "bg-teal-100 text-teal-700",
	};

	const statusDotClass: Record<string, string> = {
		done: "bg-emerald-500",
		running: "bg-amber-500",
		error: "bg-red-500",
		idle: "bg-muted-foreground/40",
	};

	const allServices = $derived(serviceList.data ?? []);
	const matching = $derived(filterServices(allServices, filter));
	const shown = $derived(paginate(matching, page));
	const types = $derived([...new Set(allServices.map((s) => s.service_type))].sort());
	const statuses = $derived([...new Set(allServices.map((s) => s.status))].sort());
	const projects = $derived(
		[...new Map(allServices.map((s) => [s.project_id, s.project_name]))].sort((a, b) => a[1].localeCompare(b[1])),
	);
	const serviceById = $derived(new Map(allServices.map((s) => [s.id, s])));

	const selectClass = "h-9 rounded-md border border-input bg-background px-3 text-sm";

	function resetPage() {
		page = 1;
	}

	function formatDate(value: string): string {
		return new Date(value).toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" });
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-1">
				<h1 class="text-2xl font-semibold tracking-tight">Overview</h1>
				<p class="text-sm text-muted-foreground">
					Everything running on this instance — services, backups, domains and deployments.
				</p>
			</div>

			{#if stats.data}
				<div class="grid grid-cols-2 sm:grid-cols-4 gap-4">
					<div class="rounded-xl border bg-background p-4 flex flex-col gap-1">
						<span class="text-xs uppercase tracking-wider text-muted-foreground">Services</span>
						<span class="text-2xl font-semibold tabular-nums">{(stats.data.applications ?? 0) + (stats.data.composes ?? 0) + (stats.data.databases ?? 0)}</span>
					</div>
					<div class="rounded-xl border bg-background p-4 flex flex-col gap-1">
						<span class="text-xs uppercase tracking-wider text-muted-foreground">Running</span>
						<span class="text-2xl font-semibold tabular-nums text-amber-600">{stats.data.deployments_running}</span>
					</div>
					<div class="rounded-xl border bg-background p-4 flex flex-col gap-1">
						<span class="text-xs uppercase tracking-wider text-muted-foreground">Queued</span>
						<span class="text-2xl font-semibold tabular-nums">{stats.data.deployments_queued}</span>
					</div>
					<div class="rounded-xl border bg-background p-4 flex flex-col gap-1">
						<span class="text-xs uppercase tracking-wider text-muted-foreground">Domains</span>
						<span class="text-2xl font-semibold tabular-nums">{stats.data.domains}</span>
					</div>
				</div>
			{/if}

			<Tabs bind:value={tab}>
				<TabsList>
					<TabsTrigger value="services">Services</TabsTrigger>
					<TabsTrigger value="backups">Backups</TabsTrigger>
					<TabsTrigger value="domains">Domains</TabsTrigger>
					<TabsTrigger value="deployments">Deployments</TabsTrigger>
				</TabsList>

				<TabsContent value="services">
					<div class="flex flex-wrap items-center gap-3 py-4">
						<Input class="w-64" placeholder="Search services..." aria-label="Search services" bind:value={filter.search} oninput={resetPage} />
						<select class={selectClass} aria-label="Type" bind:value={filter.type} onchange={resetPage}>
							<option value="">All types</option>
							{#each types as type (type)}<option value={type}>{typeLabels[type] ?? type}</option>{/each}
						</select>
						<select class={selectClass} aria-label="Status" bind:value={filter.status} onchange={resetPage}>
							<option value="">All statuses</option>
							{#each statuses as status (status)}<option value={status}>{status}</option>{/each}
						</select>
						<select class={selectClass} aria-label="Project" bind:value={filter.projectId} onchange={resetPage}>
							<option value="">All projects</option>
							{#each projects as [id, name] (id)}<option value={id}>{name}</option>{/each}
						</select>
					</div>
					{#if serviceList.isLoading}
						<div class="flex flex-col gap-2">
							{#each Array(5) as _}
								<Skeleton class="h-12 w-full rounded-lg" />
							{/each}
						</div>
					{:else if serviceList.error && !serviceList.data}
						<p class="text-sm text-destructive">{serviceList.error}</p>
					{:else if matching.length === 0}
						<div class="flex flex-col items-center justify-center gap-3 py-16 text-center text-sm text-muted-foreground">
							<LayoutGrid class="size-8 opacity-40" />
							<span>{allServices.length ? "No services match your filters." : "No services yet."}</span>
						</div>
					{:else}
						<div class="rounded-xl border overflow-x-auto">
							<table class="w-full text-sm">
								<thead class="border-b bg-muted/40 text-left text-xs uppercase tracking-wider text-muted-foreground">
									<tr>
										<th class="px-5 py-3 font-medium">Name</th>
										<th class="px-5 py-3 font-medium">Project</th>
										<th class="px-5 py-3 font-medium">Type</th>
										<th class="px-5 py-3 font-medium">Server</th>
										<th class="px-5 py-3 font-medium">Status</th>
										<th class="px-5 py-3 font-medium text-right">Last deploy</th>
										<th class="px-5 py-3 font-medium text-right">Created</th>
									</tr>
								</thead>
								<tbody class="divide-y">
									{#each shown.rows as service (service.service_type + service.id)}
										<tr class="hover:bg-muted/40 transition-colors">
											<td class="px-5 py-3.5 font-medium"><a class="hover:underline" href={serviceHref(service)} use:link>{service.name}</a></td>
											<td class="px-5 py-3.5 text-muted-foreground"><a class="hover:underline" href={environmentHref(service.project_id, service.environment_id)} use:link>{service.project_name} / {service.environment_name}</a></td>
											<td class="px-5 py-3.5">
												<span class="text-xs px-1.5 py-0.5 rounded-full {typeBadges[service.service_type] ?? 'bg-muted text-muted-foreground'}">
													{typeLabels[service.service_type] ?? service.service_type}
												</span>
											</td>
											<td class="px-5 py-3.5 text-muted-foreground">{service.server_name ?? "Local"}</td>
											<td class="px-5 py-3.5">
												<span class="flex items-center gap-2">
													<span class="size-2 rounded-full shrink-0 {statusDotClass[service.status] ?? statusDotClass.idle}" aria-hidden="true"></span>
													<span class="text-xs text-muted-foreground">{service.status}</span>
												</span>
											</td>
											<td class="px-5 py-3.5 text-xs text-muted-foreground text-right">{service.last_deploy_at ? formatDate(service.last_deploy_at) : "-"}</td>
											<td class="px-5 py-3.5 text-xs text-muted-foreground text-right">{formatDate(service.created_at)}</td>
										</tr>
									{/each}
								</tbody>
							</table>
						</div>
						<div class="flex items-center justify-between pt-3 text-xs text-muted-foreground">
							<span>{matching.length} of {allServices.length} services</span>
							<div class="flex items-center gap-2">
								<Button variant="outline" size="sm" disabled={shown.page <= 1} onclick={() => (page = shown.page - 1)}>Previous</Button>
								<span>Page {shown.page} of {shown.pages}</span>
								<Button variant="outline" size="sm" disabled={shown.page >= shown.pages} onclick={() => (page = shown.page + 1)}>Next</Button>
							</div>
						</div>
					{/if}
				</TabsContent>

				<TabsContent value="backups">
					{#if backups.isLoading}
						<div class="flex flex-col gap-2 py-4">
							{#each Array(4) as _}
								<Skeleton class="h-12 w-full rounded-lg" />
							{/each}
						</div>
					{:else if !backups.data?.length}
						<div class="flex flex-col items-center justify-center gap-3 py-16 text-center text-sm text-muted-foreground">
							<Boxes class="size-8 opacity-40" />
							<span>No backups configured.</span>
						</div>
					{:else}
						<div class="rounded-xl border overflow-hidden mt-2">
							<div class="grid grid-cols-[1fr_1fr_140px_100px] gap-4 px-5 py-3 border-b text-xs text-muted-foreground font-medium uppercase tracking-wider bg-muted/40">
								<span>Service Type</span>
								<span>Service</span>
								<span>Schedule</span>
								<span>Enabled</span>
							</div>
							<div class="divide-y">
								{#each backups.data as backup (backup.id)}
									<div class="grid grid-cols-[1fr_1fr_140px_100px] gap-4 px-5 py-3.5 items-center hover:bg-muted/40 transition-colors">
										<span class="text-sm font-medium">{backup.service_type}</span>
										<span class="text-xs text-muted-foreground font-mono truncate">{backup.app_name}</span>
										<span class="text-xs text-muted-foreground font-mono">{backup.schedule ?? "—"}</span>
										<span class="text-xs {backup.enabled ? 'text-emerald-600' : 'text-muted-foreground'}">{backup.enabled ? "Enabled" : "Disabled"}</span>
									</div>
								{/each}
							</div>
						</div>
					{/if}
				</TabsContent>

				<TabsContent value="domains">
					{#if domains.isLoading}
						<div class="flex flex-col gap-2 py-4">
							{#each Array(4) as _}
								<Skeleton class="h-12 w-full rounded-lg" />
							{/each}
						</div>
					{:else if !domains.data?.length}
						<div class="flex flex-col items-center justify-center gap-3 py-16 text-center text-sm text-muted-foreground">
							<Globe class="size-8 opacity-40" />
							<span>No domains configured.</span>
						</div>
					{:else}
						<div class="rounded-xl border overflow-hidden mt-2">
							<div class="grid grid-cols-[1fr_120px_80px_160px] gap-4 px-5 py-3 border-b text-xs text-muted-foreground font-medium uppercase tracking-wider bg-muted/40">
								<span>Host</span>
								<span>Path</span>
								<span>Port</span>
								<span>Certificate</span>
							</div>
							<div class="divide-y">
								{#each domains.data as domain (domain.id)}
									<div class="grid grid-cols-[1fr_120px_80px_160px] gap-4 px-5 py-3.5 items-center hover:bg-muted/40 transition-colors">
										<a class="text-sm font-medium truncate font-mono hover:underline" href={domainServiceHref(domain)} use:link title={domain.service_name}>{domain.host}</a>
										<span class="text-xs text-muted-foreground">{domain.path ?? "/"}</span>
										<span class="text-xs text-muted-foreground">{domain.port}</span>
										<span class="text-xs text-muted-foreground">{domain.certificate_type ?? (domain.https ? "letsencrypt" : "none")}</span>
									</div>
								{/each}
							</div>
						</div>
					{/if}
				</TabsContent>

				<TabsContent value="deployments">
					{#if stats.data}
						<div class="flex items-center gap-4 py-3 text-sm">
							<span class="flex items-center gap-1.5"><span class="size-2 rounded-full bg-amber-500" aria-hidden="true"></span><span class="font-semibold tabular-nums">{stats.data.deployments_running}</span><span class="text-muted-foreground">running</span></span>
							<span class="flex items-center gap-1.5"><Rocket class="size-3 text-muted-foreground" /><span class="font-semibold tabular-nums">{stats.data.deployments_queued}</span><span class="text-muted-foreground">queued</span></span>
							<span class="flex items-center gap-1.5"><Server class="size-3 text-muted-foreground" /><span class="font-semibold tabular-nums">{stats.data.deployments_total}</span><span class="text-muted-foreground">total</span></span>
						</div>
					{/if}
					{#if deployments.isLoading}
						<div class="flex flex-col gap-2 py-2">
							{#each Array(5) as _}
								<Skeleton class="h-12 w-full rounded-lg" />
							{/each}
						</div>
					{:else if !deployments.data?.length}
						<div class="flex flex-col items-center justify-center gap-3 py-16 text-center text-sm text-muted-foreground">
							<Rocket class="size-8 opacity-40" />
							<span>No deployments yet.</span>
						</div>
					{:else}
						<div class="rounded-xl border overflow-hidden">
							<div class="grid grid-cols-[auto_1fr_1fr_120px_120px] gap-4 px-5 py-3 border-b text-xs text-muted-foreground font-medium uppercase tracking-wider bg-muted/40">
								<span class="w-3"></span>
								<span>Name</span>
								<span>Service</span>
								<span>Status</span>
								<span class="text-right">Started</span>
							</div>
							<div class="divide-y">
								{#each deployments.data.slice(0, 50) as deployment (deployment.id)}
									{@const owner = serviceById.get(deployment.application_id ?? deployment.compose_id ?? "")}
									<div class="grid grid-cols-[auto_1fr_1fr_120px_120px] gap-4 px-5 py-3.5 items-center hover:bg-muted/40 transition-colors">
										<span class="size-2.5 rounded-full shrink-0 {statusDotClass[deployment.status ?? "idle"] ?? statusDotClass.idle}" aria-hidden="true"></span>
										<span class="text-sm font-medium truncate">{deployment.title}</span>
										<span class="text-sm text-muted-foreground truncate">
											{#if owner}<a class="hover:underline" href={serviceHref(owner)} use:link>{owner.name}</a>{:else}{deployment.application_id ?? deployment.compose_id ?? "-"}{/if}
										</span>
										<span class="text-xs text-muted-foreground">{deployment.status ?? "idle"}</span>
										<span class="text-xs text-muted-foreground text-right">{formatDate(deployment.created_at)}</span>
									</div>
								{/each}
							</div>
						</div>
					{/if}
				</TabsContent>
			</Tabs>
		</div>
	</Card>
</div>
