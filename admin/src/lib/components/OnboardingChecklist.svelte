<script lang="ts">
	import { push } from "svelte-spa-router";
	import { ArrowRight, CheckCircle2, Circle, Rocket } from "lucide-svelte";
	import {
		applicationsApi,
		destinationsApi,
		environmentsApi,
		onboardingApi,
		overviewApi,
		projectsApi,
	} from "$lib/api/client";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { branding } from "$lib/stores/branding.svelte";

	// What a new instance needs, as a short list (UI-020). Each line says whether it is done, from
	// what the panel has, and does it here or says where to. Hiding the list is kept per user.
	let { onchange }: { onchange: () => void } = $props();

	const projects = useQuery(() => projectsApi.list());
	const stats = useQuery(() => overviewApi.stats());
	const destinations = useQuery(() => destinationsApi.list());

	// The quickstart and the templates need an environment: the first one of the first project.
	let firstEnvId = $state<string | null>(null);
	$effect(() => {
		const first = projects.data?.[0];
		if (first && firstEnvId === null) {
			environmentsApi.list(first.id)
				.then((envs) => (firstEnvId = envs[0]?.id ?? null))
				.catch(() => (firstEnvId = null));
		}
	});
	const templatesHref = $derived(
		projects.data?.[0] && firstEnvId
			? `/dashboard/project/${projects.data[0].id}/environment/${firstEnvId}/templates`
			: "/dashboard/projects",
	);

	let newProjectName = $state("");
	const createProject = useMutation(
		() => projectsApi.create({ name: newProjectName.trim() }),
		{
			onSuccess: () => {
				newProjectName = "";
				void projects.refetch();
				onchange();
			},
		},
	);
	const quickstart = useMutation(() => applicationsApi.nginxQuickstart(firstEnvId ?? ""), {
		onSuccess: () => {
			void stats.refetch();
			onchange();
		},
	});
	const hide = useMutation(() => onboardingApi.complete(), { onSuccess: () => onchange() });

	let steps = $derived([
		{ title: "Create a project", done: (projects.data?.length ?? 0) > 0, href: "/dashboard/projects", link: "Go to projects" },
		{
			title: "Deploy an application, a compose or a database",
			done: (stats.data ? stats.data.applications + stats.data.composes + stats.data.databases : 0) > 0,
			href: templatesHref,
			link: "From a template",
		},
		{
			title: "Point a domain at it",
			done: (stats.data?.domains ?? 0) > 0,
			href: "/dashboard/projects",
			link: "Go to projects",
		},
		{
			title: "Add an S3 destination, where the backups go",
			done: (destinations.data?.length ?? 0) > 0,
			href: "/dashboard/settings/destinations",
			link: "Add a destination",
		},
	]);
	let doneCount = $derived(steps.filter((step) => step.done).length);
</script>

<div class="flex flex-col gap-4 rounded-xl border bg-muted/30 p-5" aria-label="Get started">
	<div class="flex flex-wrap items-center justify-between gap-2">
		<h2 class="flex items-center gap-2 text-sm font-semibold">
			<Rocket class="size-4 text-muted-foreground" />
			Get started with {branding.name}
		</h2>
		<div class="flex items-center gap-3">
			<span class="text-xs text-muted-foreground">{doneCount} of {steps.length} done</span>
			<Button variant="ghost" size="sm" disabled={hide.isPending} onclick={() => hide.mutate()}>
				{hide.isPending ? "Hiding…" : "Hide this list"}
			</Button>
		</div>
	</div>
	{#if hide.error}
		<p role="alert" class="text-xs text-destructive">{hide.error}</p>
	{/if}

	<ol class="flex flex-col gap-2">
		{#each steps as step, i (step.title)}
			<li class="flex flex-wrap items-center gap-3 rounded-lg border bg-background px-4 py-3">
				{#if step.done}
					<CheckCircle2 class="size-4 shrink-0 text-emerald-600" />
				{:else}
					<Circle class="size-4 shrink-0 text-muted-foreground" />
				{/if}
				<span class="flex-1 text-sm {step.done ? 'text-muted-foreground' : ''}">
					{i + 1}. {step.title}
				</span>

				{#if i === 0 && !step.done}
					<Input
						placeholder="my-project"
						aria-label="New project name"
						class="w-40"
						bind:value={newProjectName}
					/>
					<Button
						size="sm"
						disabled={!newProjectName.trim() || createProject.isPending}
						onclick={() => createProject.mutate()}
					>
						{createProject.isPending ? "Creating…" : "Create project"}
					</Button>
					{#if createProject.error}
						<p role="alert" class="w-full text-xs text-destructive">{createProject.error}</p>
					{/if}
				{:else if i === 1 && !step.done}
					<Button
						variant="outline"
						size="sm"
						disabled={!firstEnvId || quickstart.isPending}
						onclick={() => quickstart.mutate()}
					>
						{quickstart.isPending ? "Deploying…" : firstEnvId ? "Deploy nginx quickstart" : "Needs a project with an environment"}
					</Button>
					{#if firstEnvId}
						<Button variant="ghost" size="sm" onclick={() => push(step.href)}>
							{step.link}
							<ArrowRight class="size-3.5" />
						</Button>
					{/if}
					{#if quickstart.error}
						<p role="alert" class="w-full text-xs text-destructive">{quickstart.error}</p>
					{/if}
				{:else if !step.done}
					<Button variant="ghost" size="sm" onclick={() => push(step.href)}>
						{step.link}
						<ArrowRight class="size-3.5" />
					</Button>
				{/if}
			</li>
		{/each}
	</ol>
</div>
