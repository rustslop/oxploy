<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { automationApi } from "$lib/api/client";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Textarea } from "$lib/components/ui/textarea";

	let notice = $state("");

	const procedures = useQuery(() => automationApi.listProcedures());
	const actions = useQuery(() => automationApi.listActions());
	const runs = useQuery(() => automationApi.listRuns());
	const schedules = useQuery(() => automationApi.listSchedules());
	const repos = useQuery(() => automationApi.listRepos());
	const syncs = useQuery(() => automationApi.listSyncs());
	const webhooks = useQuery(() => automationApi.listWebhooks());

	async function act(label: string, fn: () => Promise<unknown>) {
		try {
			await fn();
			notice = `${label} done.`;
		} catch (e) {
			notice = `${label} failed: ${e instanceof Error ? e.message : String(e)}`;
		}
	}

	// Procedures
	let procName = $state("");
	let procStages = $state('[[{"kind":"command","command":"echo hello"}]]');
	async function createProcedure() {
		let stages: unknown;
		try {
			stages = JSON.parse(procStages);
		} catch {
			notice = "Stages must be valid JSON.";
			return;
		}
		await act("Create procedure", () => automationApi.createProcedure({ name: procName, stages: stages as unknown[][] }));
		procName = "";
		void procedures.refetch();
	}

	// Actions
	let actionName = $state("");
	let actionRuntime = $state("python");
	let actionScript = $state('print(client.get("/api/v1/applications"))');
	async function createAction() {
		await act("Create action", () =>
			automationApi.createAction({ name: actionName, runtime: actionRuntime, script: actionScript }),
		);
		actionName = "";
		void actions.refetch();
	}

	// Batch
	let batchKind = $state("application");
	let batchPattern = $state("");
	let batchMatches = $state<{ id: string; name: string; app_name: string }[]>([]);
	async function previewBatch() {
		try {
			const r = await automationApi.batchPreview({ kind: batchKind, pattern: batchPattern });
			batchMatches = r.matches;
			notice = `${r.matches.length} match(es).`;
		} catch (e) {
			notice = `Preview failed: ${e instanceof Error ? e.message : String(e)}`;
		}
	}

	// Schedules
	let schedName = $state("");
	let schedTargetType = $state("procedure");
	let schedTargetId = $state("");
	let schedExpression = $state("Every day at 03:00");
	async function createSchedule() {
		await act("Create schedule", () =>
			automationApi.createSchedule({
				name: schedName,
				target_type: schedTargetType,
				target_id: schedTargetId,
				expression: schedExpression,
			}),
		);
		void schedules.refetch();
	}

	// Repos
	let repoName = $state("");
	let repoUrl = $state("");
	let repoBranch = $state("");
	let repoScript = $state("echo deployed");
	async function createRepo() {
		await act("Create repo", () =>
			automationApi.createRepo({
				name: repoName,
				git_url: repoUrl,
				branch: repoBranch || undefined,
				script: repoScript,
			}),
		);
		void repos.refetch();
	}

	// Syncs
	let syncName = $state("");
	let syncSource = $state("ui");
	let syncGitUrl = $state("");
	let syncToml = $state('version = 1\nresources = []\n');
	let syncDiff = $state("");
	async function createSync() {
		await act("Create sync", () =>
			automationApi.createSync({
				name: syncName,
				source_type: syncSource,
				git_url: syncSource === "git" ? syncGitUrl : undefined,
				toml_text: syncSource === "ui" ? syncToml : undefined,
			}),
		);
		void syncs.refetch();
	}
	async function previewSync(id: string) {
		try {
			const r = await automationApi.previewSync(id);
			syncDiff = JSON.stringify(r.diff, null, 2) + (r.applied ? "\n(applied: auto-apply is on)" : "");
		} catch (e) {
			notice = `Preview failed: ${e instanceof Error ? e.message : String(e)}`;
		}
	}

	// Webhooks
	let hookName = $state("");
	let hookTargetType = $state("application");
	let hookTargetId = $state("");
	let hookBranch = $state("");
	let hookSecret = $state("");
	async function createWebhook() {
		try {
			const h = await automationApi.createWebhook({
				name: hookName,
				target_type: hookTargetType,
				target_id: hookTargetId,
				branch_filter: hookBranch || undefined,
			});
			hookSecret = h.secret ?? "";
			notice = `Webhook created: ${h.trigger_path} (secret shown once in the field below).`;
		} catch (e) {
			notice = `Create webhook failed: ${e instanceof Error ? e.message : String(e)}`;
		}
		void webhooks.refetch();
	}

	// Config as code
	let configToml = $state("");
	async function exportAll() {
		try {
			const r = await automationApi.exportConfig({ all: true });
			configToml = r.toml;
			notice = `Exported ${r.resources} resource(s).`;
		} catch (e) {
			notice = `Export failed: ${e instanceof Error ? e.message : String(e)}`;
		}
	}
	async function importToml() {
		await act("Import", () => automationApi.importConfig({ toml: configToml }));
	}

	// Copy
	let copyType = $state("application");
	let copyId = $state("");
	let copyName = $state("");
	let copyResult = $state("");
	async function copyResource() {
		try {
			const r = await automationApi.copyConfig({ resource_type: copyType, id: copyId, name: copyName || undefined });
			copyResult = `${r.type}:${r.id} (${r.name})`;
			notice = `Copied to ${r.name}.`;
		} catch (e) {
			notice = `Copy failed: ${e instanceof Error ? e.message : String(e)}`;
		}
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-8">
			<h1 class="text-2xl font-semibold tracking-tight">Automation</h1>
			{#if notice}
				<div class="rounded-lg border px-4 py-3 text-sm">{notice}</div>
			{/if}

			<section class="flex flex-col gap-3">
				<h2 class="text-lg font-semibold">Procedures</h2>
				<p class="text-sm text-muted-foreground">Stages run in order; actions in a stage run in parallel. Stage JSON steps: deploy_application, deploy_compose, deploy_database, run_action, run_repo, command.</p>
				<div class="grid gap-2 sm:max-w-xl">
					<Label for="proc-name">Name</Label>
					<Input id="proc-name" bind:value={procName} placeholder="Nightly checks" />
					<Label for="proc-stages">Stages (JSON)</Label>
					<Textarea id="proc-stages" bind:value={procStages} rows={3} />
					<div><Button onclick={createProcedure} disabled={!procName}>Create procedure</Button></div>
				</div>
				{#each procedures.data ?? [] as p (p.id)}
					<div class="flex items-center justify-between border-b py-2 text-sm">
						<span>{p.name} <span class="text-muted-foreground">({p.enabled ? "enabled" : "disabled"})</span></span>
						<span class="flex gap-1">
							<Button size="sm" variant="outline" onclick={() => void act("Run procedure", () => automationApi.runProcedure(p.id)).then(() => runs.refetch())}>Run</Button>
							<Button size="sm" variant="ghost" onclick={() => void act("Delete procedure", () => automationApi.deleteProcedure(p.id)).then(() => procedures.refetch())}>Delete</Button>
						</span>
					</div>
				{:else}
					<p class="text-sm text-muted-foreground">No procedures yet.</p>
				{/each}
			</section>

			<section class="flex flex-col gap-3">
				<h2 class="text-lg font-semibold">Scripted actions</h2>
				<p class="text-sm text-muted-foreground">Scripts run in an isolated container with a short-lived token scoped to your permissions. Python scripts get a <code>client</code> helper (get/post/patch/delete).</p>
				<div class="grid gap-2 sm:max-w-xl">
					<Label for="action-name">Name</Label>
					<Input id="action-name" bind:value={actionName} placeholder="List apps" />
					<Label for="action-runtime">Runtime</Label>
					<select id="action-runtime" bind:value={actionRuntime} class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm">
						<option value="python">python</option>
						<option value="sh">sh</option>
					</select>
					<Label for="action-script">Script</Label>
					<Textarea id="action-script" bind:value={actionScript} rows={4} />
					<div><Button onclick={createAction} disabled={!actionName || !actionScript}>Create action</Button></div>
				</div>
				{#each actions.data ?? [] as a (a.id)}
					<div class="flex items-center justify-between border-b py-2 text-sm">
						<span>{a.name} <span class="text-muted-foreground">({a.runtime})</span></span>
						<span class="flex gap-1">
							<Button size="sm" variant="outline" onclick={() => void act("Run action", () => automationApi.runAction(a.id)).then(() => runs.refetch())}>Run</Button>
							<Button size="sm" variant="ghost" onclick={() => void act("Delete action", () => automationApi.deleteAction(a.id)).then(() => actions.refetch())}>Delete</Button>
						</span>
					</div>
				{:else}
					<p class="text-sm text-muted-foreground">No actions yet.</p>
				{/each}
			</section>

			<section class="flex flex-col gap-3">
				<h2 class="text-lg font-semibold">Batch by name pattern</h2>
				<div class="flex flex-wrap items-end gap-2">
					<div class="grid gap-2">
						<Label for="batch-kind">Kind</Label>
						<select id="batch-kind" bind:value={batchKind} class="flex h-9 rounded-md border border-input bg-transparent px-3 py-1 text-sm">
							<option value="application">application</option>
							<option value="compose">compose</option>
						</select>
					</div>
					<div class="grid gap-2">
						<Label for="batch-pattern">Pattern</Label>
						<Input id="batch-pattern" bind:value={batchPattern} placeholder="api-*" />
					</div>
					<Button variant="outline" onclick={previewBatch} disabled={!batchPattern}>Preview</Button>
					<Button onclick={() => void act("Batch run", () => automationApi.batchRun({ kind: batchKind, pattern: batchPattern })).then(() => runs.refetch())} disabled={!batchPattern}>Run batch</Button>
				</div>
				{#if batchMatches.length}
					<ul class="text-sm list-disc pl-5">
						{#each batchMatches as m (m.id)}<li>{m.name} ({m.app_name})</li>{/each}
					</ul>
				{/if}
			</section>

			<section class="flex flex-col gap-3">
				<h2 class="text-lg font-semibold">Schedules</h2>
				<div class="grid gap-2 sm:max-w-xl">
					<Label for="sched-name">Name</Label>
					<Input id="sched-name" bind:value={schedName} />
					<Label for="sched-target-type">Target type</Label>
					<select id="sched-target-type" bind:value={schedTargetType} class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm">
						<option value="procedure">procedure</option>
						<option value="action">action</option>
						<option value="repo">repo</option>
					</select>
					<Label for="sched-target-id">Target ID</Label>
					<Input id="sched-target-id" bind:value={schedTargetId} />
					<Label for="sched-expression">Schedule (cron or plain English)</Label>
					<Input id="sched-expression" bind:value={schedExpression} placeholder="Every day at 03:00" />
					<div><Button onclick={createSchedule} disabled={!schedName || !schedTargetId}>Create schedule</Button></div>
				</div>
				{#each schedules.data ?? [] as s (s.id)}
					<div class="flex items-center justify-between border-b py-2 text-sm">
						<span>{s.name} — <code>{s.expression}</code> <span class="text-muted-foreground">next: {s.next_run_at ?? "—"} · last: {s.last_run_at ?? "never"}</span></span>
						<Button size="sm" variant="ghost" onclick={() => void act("Delete schedule", () => automationApi.deleteSchedule(s.id)).then(() => schedules.refetch())}>Delete</Button>
					</div>
				{:else}
					<p class="text-sm text-muted-foreground">No automation schedules yet.</p>
				{/each}
			</section>

			<section class="flex flex-col gap-3">
				<h2 class="text-lg font-semibold">Repo resources</h2>
				<div class="grid gap-2 sm:max-w-xl">
					<Label for="repo-name">Name</Label>
					<Input id="repo-name" bind:value={repoName} />
					<Label for="repo-url">Git URL</Label>
					<Input id="repo-url" bind:value={repoUrl} placeholder="https://github.com/org/repo.git" />
					<Label for="repo-branch">Branch</Label>
					<Input id="repo-branch" bind:value={repoBranch} />
					<Label for="repo-script">Script after clone/pull</Label>
					<Textarea id="repo-script" bind:value={repoScript} rows={2} />
					<div><Button onclick={createRepo} disabled={!repoName || !repoUrl}>Create repo</Button></div>
				</div>
				{#each repos.data ?? [] as r (r.id)}
					<div class="flex items-center justify-between border-b py-2 text-sm">
						<span>{r.name} <span class="text-muted-foreground">({r.git_url})</span></span>
						<span class="flex gap-1">
							<Button size="sm" variant="outline" onclick={() => void act("Run repo", () => automationApi.runRepo(r.id)).then(() => runs.refetch())}>Run</Button>
							<Button size="sm" variant="ghost" onclick={() => void act("Delete repo", () => automationApi.deleteRepo(r.id)).then(() => repos.refetch())}>Delete</Button>
						</span>
					</div>
				{:else}
					<p class="text-sm text-muted-foreground">No repos yet.</p>
				{/each}
			</section>

			<section class="flex flex-col gap-3">
				<h2 class="text-lg font-semibold">Resource sync</h2>
				<div class="grid gap-2 sm:max-w-xl">
					<Label for="sync-name">Name</Label>
					<Input id="sync-name" bind:value={syncName} />
					<Label for="sync-source">Source</Label>
					<select id="sync-source" bind:value={syncSource} class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm">
						<option value="ui">ui (paste TOML)</option>
						<option value="git">git (TOML in a repository)</option>
					</select>
					{#if syncSource === "git"}
						<Label for="sync-git-url">Git URL</Label>
						<Input id="sync-git-url" bind:value={syncGitUrl} />
					{:else}
						<Label for="sync-toml">TOML</Label>
						<Textarea id="sync-toml" bind:value={syncToml} rows={5} />
					{/if}
					<div><Button onclick={createSync} disabled={!syncName}>Create sync</Button></div>
				</div>
				{#each syncs.data ?? [] as s (s.id)}
					<div class="flex items-center justify-between border-b py-2 text-sm">
						<span>{s.name} <span class="text-muted-foreground">({s.source_type}{s.delete_enabled ? ", deletes on" : ""})</span></span>
						<span class="flex gap-1">
							<Button size="sm" variant="outline" onclick={() => void previewSync(s.id)}>Preview</Button>
							<Button size="sm" variant="outline" onclick={() => void act("Apply sync", () => automationApi.applySync(s.id))}>Apply</Button>
							<Button size="sm" variant="outline" onclick={() => void act("Commit back", () => automationApi.commitBackSync(s.id))}>Commit UI changes back</Button>
							<Button size="sm" variant="ghost" onclick={() => void act("Delete sync", () => automationApi.deleteSync(s.id)).then(() => syncs.refetch())}>Delete</Button>
						</span>
					</div>
				{:else}
					<p class="text-sm text-muted-foreground">No syncs yet.</p>
				{/each}
				{#if syncDiff}
					<pre class="rounded-lg border p-3 text-xs overflow-auto max-h-80">{syncDiff}</pre>
				{/if}
			</section>

			<section class="flex flex-col gap-3">
				<h2 class="text-lg font-semibold">Signed webhooks</h2>
				<div class="grid gap-2 sm:max-w-xl">
					<Label for="hook-name">Name</Label>
					<Input id="hook-name" bind:value={hookName} />
					<Label for="hook-target-type">Target type</Label>
					<select id="hook-target-type" bind:value={hookTargetType} class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm">
						<option value="application">application</option>
						<option value="compose">compose</option>
						<option value="procedure">procedure</option>
						<option value="action">action</option>
						<option value="repo">repo</option>
					</select>
					<Label for="hook-target-id">Target ID</Label>
					<Input id="hook-target-id" bind:value={hookTargetId} />
					<Label for="hook-branch">Branch filter (optional)</Label>
					<Input id="hook-branch" bind:value={hookBranch} placeholder="main" />
					<div><Button onclick={createWebhook} disabled={!hookName || !hookTargetId}>Create webhook</Button></div>
					{#if hookSecret}
						<Label for="hook-secret">Signing secret (shown once)</Label>
						<Input id="hook-secret" value={hookSecret} readonly />
					{/if}
				</div>
				{#each webhooks.data ?? [] as h (h.id)}
					<div class="flex items-center justify-between border-b py-2 text-sm">
						<span>{h.name} — <code>{h.trigger_path}</code> <span class="text-muted-foreground">({h.target_type}{h.branch_filter ? `, branch ${h.branch_filter}` : ""})</span></span>
						<Button size="sm" variant="ghost" onclick={() => void act("Delete webhook", () => automationApi.deleteWebhook(h.id)).then(() => webhooks.refetch())}>Delete</Button>
					</div>
				{:else}
					<p class="text-sm text-muted-foreground">No webhooks yet.</p>
				{/each}
			</section>

			<section class="flex flex-col gap-3">
				<h2 class="text-lg font-semibold">Runs</h2>
				{#each runs.data ?? [] as r (r.id)}
					<div class="flex items-center justify-between border-b py-2 text-sm">
						<span>{r.kind} · {r.status} <span class="text-muted-foreground">{r.created_at}</span>{#if r.error}<span class="text-destructive"> — {r.error}</span>{/if}</span>
						{#if r.status === "running" || r.status === "queued"}
							<Button size="sm" variant="outline" onclick={() => void act("Cancel run", () => automationApi.cancelRun(r.id)).then(() => runs.refetch())}>Cancel</Button>
						{/if}
					</div>
				{:else}
					<p class="text-sm text-muted-foreground">No runs yet.</p>
				{/each}
			</section>

			<section class="flex flex-col gap-3">
				<h2 class="text-lg font-semibold">Config as code (TOML)</h2>
				<p class="text-sm text-muted-foreground">Exports carry secrets as references only, never values.</p>
				<div class="flex gap-2">
					<Button variant="outline" onclick={exportAll}>Export all</Button>
					<Button onclick={importToml} disabled={!configToml}>Import TOML below</Button>
				</div>
				<Textarea bind:value={configToml} rows={8} placeholder="Exported TOML appears here; paste TOML to import." />
			</section>

			<section class="flex flex-col gap-3">
				<h2 class="text-lg font-semibold">Copy a resource</h2>
				<p class="text-sm text-muted-foreground">Copy any resource with no running state.</p>
				<div class="grid gap-2 md:grid-cols-4 items-end">
					<div><Label for="copy-type">Resource type</Label><Input id="copy-type" bind:value={copyType} placeholder="application" /></div>
					<div><Label for="copy-id">Resource id</Label><Input id="copy-id" bind:value={copyId} placeholder="resource id" /></div>
					<div><Label for="copy-name">New name (optional)</Label><Input id="copy-name" bind:value={copyName} /></div>
					<Button onclick={copyResource} disabled={!copyId}>Copy</Button>
				</div>
				{#if copyResult}<p class="text-sm">Copied: <code>{copyResult}</code></p>{/if}
			</section>
		</div>
	</Card>
</div>