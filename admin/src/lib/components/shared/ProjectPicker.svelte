<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { apiFetchList, type Project } from "$lib/api/client";
	import type { Schema } from "$lib/api/generated";

	let {
		projects = $bindable(),
		services = $bindable(),
		withServices = false,
	}: { projects: string[]; services?: string[]; withServices?: boolean } = $props();

	const projectList = useQuery(() => apiFetchList<Project>("/projects?per_page=200"));
	const serviceList = useQuery(async () => (withServices ? apiFetchList<Schema<"ResourceItem">>("/resources") : []));

	function toggle(list: string[], id: string): string[] {
		return list.includes(id) ? list.filter((other) => other !== id) : [...list, id];
	}
</script>

<div class="flex flex-col gap-3 text-sm">
	<fieldset class="flex flex-col gap-1 max-h-40 overflow-y-auto rounded-lg border p-3">
		<legend class="px-1 font-medium">Projects</legend>
		{#each projectList.data ?? [] as project (project.id)}
			<label class="flex items-center gap-2">
				<input type="checkbox" checked={projects.includes(project.id)} onchange={() => (projects = toggle(projects, project.id))} />
				{project.name}
			</label>
		{/each}
	</fieldset>
	{#if withServices}
		<fieldset class="flex flex-col gap-1 max-h-40 overflow-y-auto rounded-lg border p-3">
			<legend class="px-1 font-medium">Services</legend>
			{#each serviceList.data ?? [] as service (service.id)}
				<label class="flex items-center gap-2">
					<input type="checkbox" checked={services?.includes(service.id)} onchange={() => (services = toggle(services ?? [], service.id))} />
					{service.project_name} / {service.name}
				</label>
			{/each}
		</fieldset>
	{/if}
</div>
