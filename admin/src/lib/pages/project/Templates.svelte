<script lang="ts">
	import { tick } from "svelte";
	import { push } from "svelte-spa-router";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { ArrowLeft, Box, FileCode2, Play, Search } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import {
		composeApi,
		domainsApi,
		environmentsApi,
		parseEnvLines,
		serversApi,
		templatesApi,
		type CatalogTemplate,
		type Domain,
	} from "$lib/api/client";

	type Values = {
		name: string;
		variables: string;
		environment_id: string;
		server_id: string;
	};

	// The form's fields are built below, once the environments and servers are read.

	const columns: Column<CatalogTemplate>[] = [
		{
			label: "Template",
			value: (template) => template.name,
			class: "font-medium",
			icon: (template) => (template.format === "blueprint" ? FileCode2 : Box),
		},
		{ label: "Category", value: (template) => template.category },
		{ label: "Source", value: (template) => (template.format === "blueprint" ? "Registry" : "Bundled") },
		{ label: "Description", value: (template) => template.description, class: "text-muted-foreground" },
	];

	const generatedColumns: Column<GeneratedValue>[] = [
		{ label: "Variable", value: (entry) => entry.key, class: "font-mono text-xs" },
		{ label: "Value", value: (entry) => entry.value, class: "font-mono text-xs" },
	];

	type GeneratedValue = { id: string; key: string; value: string };

	type Generated = {
		loading: boolean;
		error: string | null;
		masked: boolean;
		values: GeneratedValue[];
		domains: Domain[];
	};

	/** The categories of the listing, each spelled as its first template spells it. */
	function categoriesOf(templates: CatalogTemplate[]): string[] {
		const names = new Map<string, string>();
		for (const template of templates) {
			for (const category of template.category?.split(",") ?? []) {
				const name = category.trim();
				if (name && !names.has(name.toLowerCase())) names.set(name.toLowerCase(), name);
			}
		}
		return [...names.values()].sort((a, b) => a.toLowerCase().localeCompare(b.toLowerCase()));
	}

	/** As `GET /compose/templates` filters: every word of the search in the id, the name, the description or the tags, in either case. */
	function matches(template: CatalogTemplate, search: string, category: string): boolean {
		if (category && !template.category?.split(",").some((name) => name.trim() === category)) {
			return false;
		}
		const haystack =
			`${template.id} ${template.name} ${template.description} ${template.tags.join(" ")}`.toLowerCase();
		return search
			.toLowerCase()
			.split(/\s+/)
			.filter(Boolean)
			.every((word) => haystack.includes(word));
	}

	let { params }: { params: { projectId: string; envId: string } } = $props();
	const projectId = $derived(params.projectId);
	const envId = $derived(params.envId);

	let search = $state("");
	let category = $state("");
	let selected = $state<CatalogTemplate | null>(null);
	let values = $state<Values>({ name: "", variables: "", environment_id: "", server_id: "" });
	let previewRows = $state<GeneratedValue[]>([]);
	let deployed = $state<{ composeId: string; name: string } | null>(null);
	let generated = $state<Generated | null>(null);
	let formEl: HTMLDivElement | undefined = $state();

	// The listing is read once and filtered here: each call of it asks the registry when it has
	// no cached list, so a call per keystroke would wait on the network.
	const listing = useQuery(() => templatesApi.list());
	const templates = $derived(listing.data?.templates ?? null);
	const categories = $derived(templates ? categoriesOf(templates) : []);
	const shown = $derived(
		templates && templates.filter((template) => matches(template, search, category)),
	);

	const environments = useQuery(() => environmentsApi.list(projectId));
	const servers = useQuery(() => serversApi.list());

	const fields = $derived<Field<Values>[]>([
		{
			name: "name",
			label: "Name of the compose",
			kind: "text",
			required: true,
			help: "It names the project Docker deploys: use lowercase letters, digits, dashes and dots.",
		},
		{
			name: "environment_id",
			label: "Environment",
			kind: "select",
			options: (environments.data ?? []).map((e) => ({ value: e.id, label: e.name })),
			help: "The environment the compose is made in.",
		},
		{
			name: "server_id",
			label: "Server",
			kind: "select",
			options: [
			{ value: "", label: "The default server" },
			{ value: "local", label: "This host (the panel's own server)" },
			...(servers.data ?? []).filter((s) => s.id !== "local").map((s) => ({ value: s.id, label: s.name })),
		],
			help: "The server the compose runs on.",
		},
		{
			name: "variables",
			label: "Variables",
			kind: "code",
			placeholder: "KEY=value",
			help: "One KEY=value a line, for each ${KEY} of the template you want to set. Show the generated values to fill the SERVICE_* ones the deploy would make; change one here and the container gets the changed value.",
		},
	]);
	// A template deploy names no environment, so the API takes the default one of the project.
	const target = $derived(
		(environments.data ?? []).find((environment) => environment.is_default) ??
			environments.data?.[0] ??
			null,
	);

	async function readGenerated(composeId: string) {
		generated = { loading: true, error: null, masked: false, values: [], domains: [] };
		try {
			const [environment, domains] = await Promise.all([
				composeApi.getEnvironment(composeId),
				domainsApi.listByCompose(composeId),
			]);
			generated = {
				loading: false,
				error: null,
				masked: environment.masked === true,
				values: Object.entries(parseEnvLines(environment.env)).map(([key, value]) => ({
					id: key,
					key,
					value,
				})),
				domains,
			};
		} catch (e: unknown) {
			generated = {
				loading: false,
				error: e instanceof Error ? e.message : String(e),
				masked: false,
				values: [],
				domains: [],
			};
		}
	}

	const deploy = useMutation(
		() => {
			if (!selected) throw new Error("No template is chosen.");
			return templatesApi.deploy({
				name: values.name.trim(),
				project_id: projectId,
				template_id: selected.id,
				format: selected.format,
				variables: parseEnvLines(values.variables),
				environment_id: values.environment_id || undefined,
				server_id: values.server_id || undefined,
			});
		},
		{
			onSuccess: (result) => {
				deployed = { composeId: result.composeId, name: values.name.trim() };
				readGenerated(result.composeId);
			},
		},
	);

	const preview = useMutation(
		() => {
			if (!selected) throw new Error("No template is chosen.");
			return templatesApi.generatedValues({
				template_id: selected.id,
				format: selected.format,
				name: values.name.trim() || undefined,
				variables: parseEnvLines(values.variables),
				server_id: values.server_id || undefined,
			});
		},
		{
			onSuccess: (result) => {
				previewRows = Object.entries(result.values).map(([key, value]) => ({ id: key, key, value }));
			},
		},
	);

	/** Why the deploy was refused: the reasons under a field this form does not show, else its message. */
	const refused = $derived(
		Object.entries(deploy.fields)
			.filter(([name]) => !fields.some((field) => field.name === name))
			.map(([, reasons]) => reasons.join(" "))
			.join(" ") || deploy.error,
	);

	async function choose(template: CatalogTemplate) {
		// The table's row key prefixes the format for uniqueness (the same id in
		// two formats): the deploy itself names the bare id and its format.
		selected = { ...template, id: template.id.split(":").pop() ?? template.id };
		deployed = null;
		generated = null;
		deploy.reset();
		previewRows = [];
		preview.reset();
		values = { name: template.id, variables: "", environment_id: envId, server_id: "" };
		// The form is drawn now; it is brought into view once it is.
		await tick();
		formEl?.scrollIntoView({ block: "start" });
	}
</script>

<div class="flex flex-col gap-6">
	<div class="flex items-center gap-3">
		<Button
			variant="ghost"
			size="icon"
			onclick={() => push(`/dashboard/project/${projectId}/environment/${envId}`)}
		>
			<ArrowLeft class="size-4" />
		</Button>
		<div>
			<h1 class="text-2xl font-bold tracking-tight">Templates</h1>
			<p class="text-sm text-muted-foreground">
				Deploy a template as a compose, in the environment and on the server the form chooses.
			</p>
		</div>
	</div>

	{#if selected}
		<div bind:this={formEl} class="flex flex-col gap-4">
			<ResourceForm
				title="Deploy {selected.name}"
				description={selected.description}
				{fields}
				bind:values
				submitLabel="Deploy"
				pendingLabel="Deploying…"
				pending={deploy.isPending}
				error={refused}
				fieldErrors={deploy.fields}
				onsubmit={() => deploy.mutate()}
				oncancel={() => {
					selected = null;
					deployed = null;
					generated = null;
					previewRows = [];
				}}
			/>
			<div class="flex flex-col gap-3">
				<div class="flex flex-wrap items-center gap-2">
					<Button variant="outline" size="sm" onclick={() => preview.mutate()} disabled={preview.isPending}>
						{preview.isPending ? "Reading…" : "Show the values the deploy would generate"}
					</Button>
					{#if previewRows.length > 0}
						<Button variant="outline" size="sm" onclick={() => { values.variables = previewRows.map((row) => `${row.key}=${row.value}`).join("\n"); }}>
							Put these values in the form
						</Button>
					{/if}
				</div>
				{#if preview.error}<p role="alert" class="text-sm text-destructive">{preview.error}</p>{/if}
				{#if previewRows.length > 0}
					<ResourceTable columns={generatedColumns} rows={previewRows} emptyText="The template names no variable." />
					<p class="text-xs text-muted-foreground">Change a value in the Variables box and deploy: the container gets the changed value.</p>
				{/if}
			</div>
		</div>
	{/if}

	{#if deployed}
		{@const made = deployed}
		<section class="flex flex-col gap-4" aria-label="Generated values">
			<div class="flex flex-wrap items-center justify-between gap-2">
				<h2 class="text-sm font-semibold">
					{made.name} is made and its deploy is queued. These are the values the deploy generated:
				</h2>
				<Button
					variant="outline"
					size="sm"
					onclick={() =>
						push(
							`/dashboard/project/${projectId}/environment/${values.environment_id || target?.id || envId}/compose/${made.composeId}`,
						)}
				>
					Open the compose
				</Button>
			</div>
			{#if !generated || generated.loading}
				<p role="status" class="text-sm text-muted-foreground">Loading…</p>
			{:else if generated.error}
				<p role="alert" class="text-sm text-destructive">{generated.error}</p>
			{:else}
				{#if generated.masked}
					<p class="text-xs text-muted-foreground">
						Your role does not read the values of a compose, so they are masked.
					</p>
				{/if}
				<ResourceTable
					columns={generatedColumns}
					rows={generated.values}
					emptyText="The template names no variable, so the deploy made none."
				/>
				{#if generated.domains.length > 0}
					<p class="text-sm">
						Domains:
						{generated.domains
							.map((domain) => `${domain.https ? "https" : "http"}://${domain.host}`)
							.join(", ")}
					</p>
				{/if}
			{/if}
		</section>
	{/if}

	<div class="flex flex-wrap items-center gap-3">
		<div class="relative w-full max-w-xs">
			<Search class="absolute left-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" />
			<Input
				aria-label="Search templates"
				placeholder="Search templates…"
				class="pl-9"
				bind:value={search}
			/>
		</div>
		<select
			aria-label="Category"
			class="border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 rounded-lg border bg-transparent px-2.5 text-sm outline-none"
			bind:value={category}
		>
			<option value="">All categories</option>
			{#each categories as name (name)}
				<option value={name}>{name}</option>
			{/each}
		</select>
		{#if templates}
			<span class="text-sm text-muted-foreground">
				{shown?.length} of {templates.length} templates
			</span>
		{/if}
	</div>

	{#if listing.data?.remote.status === "unavailable"}
		<p class="text-xs text-muted-foreground">
			The template registry at {listing.data.remote.url} could not be reached, so the registry's
			templates are not listed. {listing.data.remote.error}
		</p>
	{/if}

	<ResourceTable
		{columns}
		rows={shown?.map((template) => ({ ...template, id: template.format + ":" + template.id }))}
		loading={listing.isLoading}
		error={listing.error}
		emptyText={search || category ? "No template matches." : "No template is listed."}
		onRetry={() => listing.refetch()}
	>
		{#snippet actions(template)}
			<Button
				variant="outline"
				size="sm"
				aria-label="Deploy {template.name}"
				onclick={() => choose(template)}
			>
				<Play class="size-4" />
			</Button>
		{/snippet}
	</ResourceTable>
</div>
