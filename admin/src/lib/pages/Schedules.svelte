<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { createMutation, useQueryClient } from "@tanstack/svelte-query";
	import { Clock, Plus, Search, Trash2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { schedulesApi } from "$lib/api/client";

	let search = $state("");
	const queryClient = useQueryClient();
	const schedules = useQuery(() => schedulesApi.list());

	const deleteMut = createMutation(() => ({
		mutationFn: (id: string) => schedulesApi.delete(id),
		onSuccess: () => queryClient.invalidateQueries({ queryKey: ["schedules"] }),
	}));

	let filtered = $derived(
		(schedules.data ?? []).filter((s: { name: string; cron_expression: string }) =>
			s.name.toLowerCase().includes(search.toLowerCase()) ||
			s.cron_expression.toLowerCase().includes(search.toLowerCase()),
		),
	);
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Schedules</h1>
				<div class="flex items-center gap-3">
					<Input class="w-56" placeholder="Search schedules..." bind:value={search} />
					<Button>
						<Plus class="size-4" />
						Create Schedule
					</Button>
				</div>
			</div>

			{#if schedules.isLoading}
				<div class="animate-pulse flex flex-col gap-3">
					{#each Array(4) as _}
						<div class="h-14 bg-muted rounded-lg"></div>
					{/each}
				</div>
			{:else if filtered.length === 0}
				<div class="flex flex-col items-center justify-center gap-4 py-20 text-center">
					<Clock class="size-10 text-muted-foreground/40" />
					<p class="text-sm text-muted-foreground">
						{search ? "No schedules match your search" : "No schedules found"}
					</p>
				</div>
			{:else}
				<div class="rounded-xl border">
					<table class="w-full text-sm">
						<thead>
							<tr class="border-b bg-muted/50">
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Name</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Cron</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Service</th>
								<th class="text-right px-5 py-3 font-medium text-muted-foreground">Actions</th>
							</tr>
						</thead>
						<tbody class="divide-y">
							{#each filtered as schedule (schedule.id)}
								<tr class="hover:bg-muted/40 transition-colors">
									<td class="px-5 py-3 font-medium">{schedule.name}</td>
									<td class="px-5 py-3"><code class="text-xs bg-muted px-1.5 py-0.5 rounded">{schedule.cron_expression}</code></td>
									<td class="px-5 py-3 text-muted-foreground">{schedule.service_type ?? "—"}</td>
									<td class="px-5 py-3 text-right">
										<Button variant="ghost" size="sm" onclick={() => deleteMut.mutate(schedule.id)}>
											<Trash2 class="size-4 text-destructive" />
										</Button>
									</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
			{/if}
		</div>
	</Card>
</div>
