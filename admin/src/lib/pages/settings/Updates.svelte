<script lang="ts">
	import { onMount } from "svelte";
	import type { Schema } from "$lib/api/generated";
	import {
		instanceSettingsApi,
		updateApi,
		type UpdateData,
		type UpdateStarted,
		type UpdateStatus,
	} from "$lib/api/client";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import SettingsForm from "$lib/components/shared/SettingsForm.svelte";
	import type { Field } from "$lib/components/shared/ResourceForm.svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
	} from "$lib/components/ui/dialog";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";

	// The update of the panel (PLT-003, PLT-004, PLT-020): whether a release is newer than the one
	// running, the update itself, what became of it, when the panel updates itself, and the releases.
	const version = useQuery(() => instanceSettingsApi.version());
	const changelog = useQuery(() => updateApi.changelog(20));
	const schedule = useQuery(() => updateApi.schedule());

	// ── The latest release ──
	let latest = $state<UpdateData | null>(null);
	let image = $state("");
	const check = useMutation(() => updateApi.check(), {
		onSuccess: (data: UpdateData) => {
			latest = data;
			image = data.image;
		},
	});

	function checkForUpdates() {
		check.reset();
		check.mutate();
	}

	// ── The update ──
	let confirmOpen = $state(false);
	const start = useMutation(() => updateApi.start(image.trim() || undefined), {
		onSuccess: (started: UpdateStarted) => {
			confirmOpen = false;
			target = started.image;
			// Which record was there before, when that was read: a record with another id is the update just started.
			lastBefore = status ? (status.last?.id ?? null) : undefined;
			sawRunning = false;
			watching = true;
			deadline = Date.now() + WATCH_LIMIT_MS;
			void poll();
		},
	});

	// ── What became of it ──
	// The panel is replaced while the update goes on, so a read that fails is not the end: the next
	// one asks again. An update this page started is followed until its own record says it ended.
	const WATCH_LIMIT_MS = 30 * 60_000;
	let status = $state<UpdateStatus | null>(null);
	let statusError = $state<string | null>(null);
	let watching = $state(false);
	let target = $state("");
	let lastBefore: string | null | undefined;
	let sawRunning = false;
	let deadline = 0;
	let timer: ReturnType<typeof setTimeout> | undefined;

	async function readStatus() {
		try {
			const read = await updateApi.status();
			status = read;
			statusError = read.error ?? null;
		} catch (e) {
			statusError = e instanceof Error ? e.message : String(e);
		}
	}

	async function poll() {
		await readStatus();
		const last = status?.last;
		if (status?.running) sawRunning = true;
		const followed = lastBefore === undefined ? sawRunning : last?.id !== lastBefore || sawRunning;
		const ended = !!last?.outcome && followed && !status?.running;
		if (watching && !ended && Date.now() < deadline) {
			timer = setTimeout(() => void poll(), 3000);
			return;
		}
		if (watching) {
			// The panel runs another version now, so what a check said before is worth nothing.
			watching = false;
			latest = null;
			void version.refetch();
			check.reset();
		} else if (status?.running) {
			timer = setTimeout(() => void poll(), 3000);
		}
	}

	onMount(() => {
		void poll();
		return () => clearTimeout(timer);
	});

	function when(seconds: number | null | undefined): string {
		return seconds ? new Date(seconds * 1000).toLocaleString() : "—";
	}

	const outcomeText: Record<string, string> = {
		done: "Done: the panel runs the new version.",
		rolled_back: "Rolled back: the new panel did not answer its health check, and the previous one is back.",
		failed: "Failed.",
	};

	const stageText: Record<string, string> = {
		backing_up: "Backing up the database",
		pulling: "Pulling the image",
		migrating: "Running the migrations",
		health_check: "Waiting for the new panel to answer its health check",
		restoring: "Putting the previous panel and the database back",
	};

	// ── When the panel updates itself ──
	type ScheduleResource = Schema<"AutoUpdateSettings"> & { id: string };
	type ScheduleValues = Pick<Schema<"AutoUpdateRequest">, "enabled" | "window" | "backup_before_update">;
	const scheduleFields: Field<ScheduleValues>[] = [
		{
			kind: "toggle",
			name: "enabled",
			label: "Update the panel on its own",
			help: "Inside the window the panel looks for a release newer than the one it runs, and installs it once per release per day.",
		},
		{
			kind: "text",
			name: "window",
			label: "Window",
			placeholder: "04:00-05:00",
			help: "From and to, as HH:MM-HH:MM, in the instance timezone. Leave empty for the default window.",
		},
		{
			kind: "toggle",
			name: "backup_before_update",
			label: "Back up the database before an update",
			help: "The dump is put back when a step after it fails.",
		},
	];
	const scheduleResource = $derived<ScheduleResource | null>(
		schedule.data ? { ...schedule.data, id: "auto-update" } : null,
	);

	const backupSentence = $derived(
		schedule.data
			? schedule.data.backupBeforeUpdate
				? "The database is dumped first."
				: "The database is not dumped first: turn the backup on in the schedule."
			: "",
	);

	function sameVersion(tag: string): boolean {
		return tag.replace(/^v/, "") === (latest?.currentVersion ?? version.data?.version);
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6">
			<div class="flex flex-col gap-1">
				<h1 class="text-2xl font-semibold tracking-tight">Updates</h1>
				<p class="text-sm text-muted-foreground">The version the panel runs, and how it takes a newer one.</p>
			</div>

			{#if version.isLoading}
				<p role="status" class="text-sm text-muted-foreground">Loading…</p>
			{:else if version.error}
				<p role="alert" class="text-sm text-destructive">{version.error}</p>
			{:else}
				<section class="flex flex-col gap-3" aria-label="Version">
					<div class="flex flex-wrap items-center gap-3">
						<span class="text-sm">Running <span class="font-mono font-semibold">{version.data?.version}</span></span>
						{#if latest}
							{#if latest.updateAvailable}
								<span class="text-sm">
									Version <span class="font-mono font-semibold">{latest.latestVersion}</span> is available.
								</span>
							{:else}
								<span class="text-sm text-muted-foreground">This is the latest release.</span>
							{/if}
						{/if}
					</div>
					<div class="flex flex-wrap items-center gap-2">
						<Button
							variant="outline"
							size="sm"
							onclick={checkForUpdates}
							disabled={check.isPending || watching || status?.running === true}
						>
							{check.isPending ? "Checking…" : "Check for updates"}
						</Button>
						<Button
							size="sm"
							onclick={() => {
								start.reset();
								confirmOpen = true;
							}}
							disabled={check.isPending || watching || status?.running === true}
						>
							{latest?.updateAvailable ? `Update to ${latest.latestVersion}` : "Update the panel"}
						</Button>
					</div>
					{#if check.error}
						<p role="alert" class="text-sm text-destructive">{check.error}</p>
					{/if}
				</section>
			{/if}

			<section class="flex flex-col gap-3" aria-label="Update status">
				<h2 class="text-sm font-semibold">Last update</h2>
				{#if watching}
					<p role="status" class="text-sm">Updating to <span class="font-mono">{target}</span>. This page keeps asking while the panel is replaced.</p>
				{/if}
				{#if statusError}
					<p role="alert" class="text-sm text-destructive">The panel could not be asked: {statusError}</p>
				{/if}
				{#if status?.last}
					{@const last = status.last}
					<dl class="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm">
						<dt class="text-muted-foreground">Started</dt>
						<dd>{when(last.startedAt)}{last.automatic ? ", on its own" : ""}</dd>
						<dt class="text-muted-foreground">Image</dt>
						<dd class="font-mono text-xs">{last.fromImage} → {last.toImage}</dd>
						<dt class="text-muted-foreground">Stage</dt>
						<dd>{stageText[last.stage] ?? last.stage}</dd>
						{#if last.backup}
							<dt class="text-muted-foreground">Backup</dt>
							<dd class="font-mono text-xs">{last.backup}</dd>
						{/if}
						{#if last.outcome}
							<dt class="text-muted-foreground">Outcome</dt>
							<dd class={last.outcome === "done" ? "text-emerald-600" : "text-destructive"}>
								{outcomeText[last.outcome] ?? last.outcome}
							</dd>
						{/if}
					</dl>
					{#if last.error}
						<p role="alert" class="text-sm text-destructive">{last.error}</p>
					{/if}
					{#if !watching && last.outcome === "done"}
						<Button size="sm" variant="outline" onclick={() => location.reload()}>Reload the page</Button>
					{/if}
					<pre class="max-h-64 overflow-auto rounded-lg border bg-muted/30 p-3 font-mono text-xs whitespace-pre-wrap" aria-label="Update log">{status.log || "The updater wrote nothing yet."}</pre>
				{:else if !statusError && !watching}
					<p class="text-sm text-muted-foreground">No update has run yet.</p>
				{/if}
				{#if watching && !status?.last?.outcome}
					<pre class="max-h-64 overflow-auto rounded-lg border bg-muted/30 p-3 font-mono text-xs whitespace-pre-wrap" aria-label="Update log">{status?.log || "The updater wrote nothing yet."}</pre>
				{/if}
			</section>

			{#if schedule.error}
				<p role="alert" class="text-sm text-destructive">{schedule.error}</p>
			{:else if scheduleResource}
				<SettingsForm
					fields={scheduleFields}
					resource={scheduleResource}
					read={(saved) => ({
						enabled: saved.enabled,
						window: saved.window,
						backup_before_update: saved.backupBeforeUpdate,
					})}
					write={(typed) =>
						updateApi.saveSchedule(typed).then((saved) => ({ ...saved, id: "auto-update" }))}
					title="Schedule"
					description="The window is read in {schedule.data?.timezone}."
					submitLabel="Save schedule"
				/>
			{/if}

			<section class="flex flex-col gap-3" aria-label="Changelog">
				<h2 class="text-sm font-semibold">Changelog</h2>
				{#if changelog.isLoading}
					<p role="status" class="text-sm text-muted-foreground">Loading…</p>
				{:else if changelog.error}
					<p role="alert" class="text-sm text-destructive">{changelog.error}</p>
				{:else if !changelog.data}
					<p role="status" class="text-sm text-muted-foreground">Loading…</p>
				{:else if changelog.data.entries.length === 0}
					<p class="text-sm text-muted-foreground">No release was found.</p>
				{:else}
					<ol class="flex flex-col divide-y rounded-xl border">
						{#each changelog.data.entries as release (release.tag_name)}
							<li class="flex flex-col gap-2 p-4">
								<div class="flex flex-wrap items-center gap-2">
									<span class="font-mono text-sm font-semibold">{release.tag_name}</span>
									{#if release.name}
										<span class="text-sm">{release.name}</span>
									{/if}
									{#if sameVersion(release.tag_name)}
										<span class="rounded-full bg-muted px-2 py-0.5 text-xs">running</span>
									{/if}
									{#if release.prerelease}
										<span class="rounded-full bg-muted px-2 py-0.5 text-xs">pre-release</span>
									{/if}
									{#if release.published_at}
										<span class="ml-auto text-xs text-muted-foreground">{new Date(release.published_at).toLocaleDateString()}</span>
									{/if}
								</div>
								{#if release.body}
									<pre class="font-sans text-sm text-muted-foreground whitespace-pre-wrap">{release.body}</pre>
								{:else}
									<p class="text-sm text-muted-foreground">No notes.</p>
								{/if}
							</li>
						{/each}
					</ol>
				{/if}
			</section>
		</div>
	</Card>
</div>

<Dialog open={confirmOpen} onOpenChange={(value) => (confirmOpen = value)}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Update the panel</DialogTitle>
			<DialogDescription>
				The container of the panel is made again from the new version, and this page may lose the panel for a minute.
				{backupSentence}
				If the new panel does not answer its health check, the previous one is put back.
			</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-2">
			<Label for="update-image">Image</Label>
			<Input id="update-image" bind:value={image} placeholder="Leave empty for the latest release" class="font-mono text-xs" />
			<p class="text-xs text-muted-foreground">The image as the registry names it. Leave the image of the latest release.</p>
		</div>
		{#if start.error}
			<p role="alert" class="text-sm text-destructive">{start.error}</p>
		{/if}
		<DialogFooter>
			<Button variant="outline" disabled={start.isPending} onclick={() => (confirmOpen = false)}>Cancel</Button>
			<Button disabled={start.isPending} onclick={() => start.mutate()}>
				{start.isPending ? "Starting…" : "Update"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
