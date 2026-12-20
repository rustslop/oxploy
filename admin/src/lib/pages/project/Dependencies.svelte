<script lang="ts">
	import { push } from "svelte-spa-router";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { ArrowLeft, Plus, Trash2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import {
		applicationsApi,
		composeApi,
		databaseApi,
		dependenciesApi,
		enginesApi,
		environmentsApi,
		type ProjectService,
	} from "$lib/api/client";
	import type { Schema } from "$lib/api/generated";

	// A dependency edge of a project (APP-022) says one service depends on another: a deploy of
	// the dependency queues the dependent once the dependency is healthy. The form picks both
	// services from those of the project; the API refuses a cycle, a service that depends on
	// itself and a service of another project.
	type Edge = Schema<"DependencyResponse">;
	type Values = { service: string; depends_on: string };

	const fields: Field<Values>[] = [
		{ kind: "select", name: "service", label: "The service that depends on another", options: [], required: true },
		{
			kind: "select",
			name: "depends_on",
			label: "It depends on",
			options: [],
			required: true,
			help: "A deploy of the dependency queues the service above once the dependency is healthy; a failed deploy of it queues nothing.",
		},
	];

	const columns: Column<Edge>[] = [
		{ label: "Service", value: (edge) => `${edge.service_name} (${edge.service_type})`, class: "font-medium" },
		{ label: "Depends on", value: (edge) => `${edge.depends_on_name} (${edge.depends_on_type})` },
		{ label: "Added", value: (edge) => when(edge.created_at) },
	];

	let { params }: { params: { projectId: string } } = $props();
	const projectId = $derived(params.projectId);

	// Every service of the project, through its environments: an application, a compose or a
	// database of any engine. An option is `type:id`, or `engine:id` for a database.
	// One source of the fan-out below must not hold the whole form: every list is
	// read within ten seconds and a slow or refused one reads as empty, so the
	// services the other sources named are still offered (found in CI 49443541492,
	// where a single list never answered and the form stayed on Loading…).
	async function within<T>(request: Promise<T[]>): Promise<T[]> {
		return await Promise.race([
			request.catch(() => []),
			new Promise<T[]>((resolve) => setTimeout(() => resolve([]), 10_000)),
		]);
	}

	const services = useQuery(async (): Promise<ProjectService[]> => {
		const [environments, engines] = await Promise.all([
			within(environmentsApi.list(projectId)),
			within(enginesApi.list()),
		]);
		const out: ProjectService[] = [];
		// Read one source at a time (each bounded by `within`): a wide parallel
		// fan-out per environment is what left this form on Loading… in CI.
		for (const environment of environments) {
			for (const application of await within(applicationsApi.listByEnv(environment.id))) {
				out.push({ type: "application", id: application.id, name: application.name });
			}
			for (const compose of await within(composeApi.listByEnv(environment.id))) {
				out.push({ type: "compose", id: compose.id, name: compose.name });
			}
			for (const engine of engines) {
				for (const database of await within(databaseApi(engine.slug).listByEnv(environment.id))) {
					out.push({ type: "database", engine: engine.slug, id: database.id, name: database.name });
				}
			}
		}
		// A database list answers every row of its engine whatever environment
		// was asked, so one database otherwise arrives once per environment and
		// the options' duplicate values break the form's keyed render (found in
		// CI: the form froze on Loading… with each_key_duplicate in the console).
		const seen = new Set<string>();
		return out.filter((service) => {
			const key = `${service.type}:${service.type === "database" ? service.engine : ""}:${service.id}`;
			if (seen.has(key)) return false;
			seen.add(key);
			return true;
		});
	});

	function label(service: ProjectService): string {
		return service.type === "database" ? `${service.engine}: ${service.name}` : `${service.type}: ${service.name}`;
	}

	const options = $derived(
		(services.data ?? []).map((service) => ({
			value: `${service.type === "database" ? service.engine : service.type}:${service.id}`,
			label: label(service),
		})),
	);
	const shownFields = $derived(
		fields.map((field): Field<Values> =>
			field.kind === "select" ? { ...field, options } : field,
		),
	);

	const edges = useQuery(() => dependenciesApi.list(projectId));

	let showAdd = $state(false);
	let values = $state<Values>({ service: "", depends_on: "" });

	function serviceOf(option: string): ProjectService | undefined {
		return (services.data ?? []).find(
			(service) => `${service.type === "database" ? service.engine : service.type}:${service.id}` === option,
		);
	}

	const addMut = useMutation(
		() => {
			const service = serviceOf(values.service);
			const dependsOn = serviceOf(values.depends_on);
			if (!service || !dependsOn) throw new Error("Pick both services.");
			return dependenciesApi.add(projectId, service, dependsOn);
		},
		{
			onSuccess: () => {
				values = { service: "", depends_on: "" };
				edges.refetch();
			},
		},
	);

	const removeMut = useMutation(
		(edge: Edge) => dependenciesApi.remove(projectId, edge.id),
		{ onSuccess: () => edges.refetch() },
	);

	function when(iso: string): string {
		const date = new Date(iso);
		return Number.isNaN(date.getTime())
			? iso
			: date.toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" });
	}
</script>

<div class="flex flex-col gap-6">
	<div class="flex flex-wrap items-center justify-between gap-3">
		<div class="flex items-center gap-3">
			<Button variant="ghost" size="icon" onclick={() => push("/dashboard/projects")}>
				<ArrowLeft class="size-4" />
			</Button>
			<div>
				<h1 class="text-2xl font-bold tracking-tight">Service Dependencies</h1>
				<p class="text-sm text-muted-foreground">
					When a service is deployed, the services that depend on it are deployed after it, once it is healthy.
				</p>
			</div>
		</div>
		<Button onclick={() => (showAdd = !showAdd)}>
			<Plus class="size-4" />
			Add Dependency
		</Button>
	</div>

	{#if showAdd}
		<section class="flex flex-col gap-3 rounded-lg border p-4 max-w-xl" aria-label="Add a dependency">
			<ResourceForm
				fields={shownFields}
				bind:values
				title="Add Dependency"
				submitLabel="Add"
				pendingLabel="Adding…"
				loading={services.isLoading}
				pending={addMut.isPending}
				error={addMut.error}
				fieldErrors={addMut.fields}
				onsubmit={() => addMut.mutate()}
				oncancel={() => (showAdd = false)}
			/>
			{#if services.error}
				<p role="alert" class="text-sm text-destructive">{services.error}</p>
			{/if}
		</section>
	{/if}

	<ResourceTable
		{columns}
		rows={edges.data}
		loading={edges.isLoading}
		error={edges.error}
		emptyText="No service of this project depends on another yet."
		onRetry={() => edges.refetch()}
	>
		{#snippet actions(edge)}
			<Button
				variant="ghost"
				size="sm"
				disabled={removeMut.isPending}
				aria-label="Remove the dependency of {edge.service_name} on {edge.depends_on_name}"
				title="Remove"
				onclick={() => removeMut.mutate(edge)}
			>
				<Trash2 class="size-4 text-destructive" />
			</Button>
		{/snippet}
	</ResourceTable>

	{#if removeMut.isError}
		<p role="alert" class="text-sm text-destructive">{removeMut.error}</p>
	{/if}
</div>
