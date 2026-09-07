<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Clock, Plus, Search, Trash2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import {
		Dialog,
		DialogContent,
		DialogHeader,
		DialogTitle,
		DialogFooter,
		DialogDescription,
	} from "$lib/components/ui/dialog";
	import { schedulesApi } from "$lib/api/client";

	let search = $state("");
	const schedules = useQuery(() => schedulesApi.list());

	// ── Create schedule state ──
	let showCreate = $state(false);
	let scheduleName = $state("");
	let scheduleCron = $state("");
	let scheduleType = $state("application");
	let scheduleCommand = $state("");

	const createMut = useMutation(
		() =>
			schedulesApi.create({
				name: scheduleName,
				cron_expression: scheduleCron,
				schedule_type: scheduleType,
				command: scheduleCommand || undefined,
			}),
		{
			onSuccess: () => {
				showCreate = false;
				scheduleName = "";
				scheduleCron = "";
				scheduleType = "application";
				scheduleCommand = "";
				schedules.refetch();
			},
		},
	);

	// ── Delete schedule ──
	const deleteMut = useMutation(
		(id: string) => schedulesApi.delete(id),
		{ onSuccess: () => schedules.refetch() },
	);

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
					<Button onclick={() => (showCreate = true)}>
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
									<td class="px-5 py-3 text-muted-foreground">{schedule.schedule_type ?? "—"}</td>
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

<Dialog open={showCreate} onOpenChange={(v) => { if (!v) showCreate = false; }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Create Schedule</DialogTitle>
			<DialogDescription>Add a new scheduled task that runs automatically on a cron schedule.</DialogDescription>
		</DialogHeader>

		<div class="grid gap-4 py-4">
			<div class="grid gap-2">
				<Label for="schedule-name">Name</Label>
				<Input
					id="schedule-name"
					placeholder="My schedule"
					bind:value={scheduleName}
				/>
			</div>

			<div class="grid gap-2">
				<Label for="schedule-cron">Cron Expression</Label>
				<Input
					id="schedule-cron"
					placeholder="*/5 * * * *"
					bind:value={scheduleCron}
				/>
			</div>

			<div class="grid gap-2">
				<Label for="schedule-type">Type</Label>
				<select
					id="schedule-type"
					class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-xs transition-colors placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
					bind:value={scheduleType}
				>
					<option value="application">Application</option>
					<option value="compose">Compose</option>
					<option value="database">Database</option>
				</select>
			</div>

			<div class="grid gap-2">
				<Label for="schedule-command">Command <span class="text-muted-foreground text-xs">(optional)</span></Label>
				<Input
					id="schedule-command"
					placeholder="Optional command to run"
					bind:value={scheduleCommand}
				/>
			</div>

			{#if createMut.isError}
				<p class="text-sm text-destructive">{createMut.error}</p>
			{/if}
		</div>

		<DialogFooter>
			<Button variant="outline" onclick={() => (showCreate = false)}>Cancel</Button>
			<Button
				onclick={() => createMut.mutate()}
				disabled={!scheduleName || !scheduleCron || createMut.isPending}
			>
				{createMut.isPending ? "Creating..." : "Create"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
