<script lang="ts">
	import { onMount } from "svelte";
	import { apiFetch, apiFetchRaw } from "$lib/api/client";
	import { Card, CardHeader, CardTitle, CardDescription, CardContent } from "$lib/components/ui/card";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Textarea } from "$lib/components/ui/textarea";
	import { Badge } from "$lib/components/ui/badge";

	type Row = Record<string, unknown>;

	let error = $state("");
	let busy = $state(false);

	function messageOf(e: unknown): string {
		return e instanceof Error ? e.message : String(e);
	}
	async function run<T>(action: () => Promise<T>): Promise<T | null> {
		busy = true;
		error = "";
		try {
			return await action();
		} catch (e) {
			error = messageOf(e);
			return null;
		} finally {
			busy = false;
		}
	}
	function rows(value: unknown): Row[] {
		return Array.isArray(value) ? (value as Row[]) : [];
	}
	function text(value: unknown): string {
		return value === null || value === undefined ? "" : String(value);
	}

	// npm registry
	let npmTokens = $state<Row[]>([]);
	let npmPackages = $state<Row[]>([]);
	let tokenName = $state("");
	let tokenAccess = $state("read");
	let tokenPattern = $state("");
	let createdToken = $state("");
	let upstreamUrl = $state("https://registry.npmjs.org");
	let upstreamEnabled = $state(true);
	let upstreamMax = $state("524288000");
	let upstreamPinned = $state("");
	let upstreamNote = $state("");

	async function loadNpm() {
		const tokens = await run(() => apiFetch<unknown>("/npm/tokens"));
		if (tokens) npmTokens = rows(tokens);
		const packages = await run(() => apiFetch<unknown>("/npm/packages"));
		if (packages) npmPackages = rows(packages);
		const upstream = await run(() => apiFetch<Row>("/npm/upstream"));
		if (upstream) {
			upstreamUrl = text(upstream.upstream_url);
			upstreamEnabled = upstream.enabled === true;
			upstreamMax = text(upstream.max_cache_bytes);
			const pinned = upstream.pinned_versions;
			upstreamPinned = Array.isArray(pinned) ? pinned.join("\n") : "";
		}
	}
	async function createToken() {
		const result = await run(() =>
			apiFetch<Row>("/npm/tokens", {
				method: "POST",
				body: JSON.stringify({
					name: tokenName,
					access: tokenAccess,
					package_pattern: tokenPattern.trim() ? tokenPattern.trim() : null,
					expires_days: null,
				}),
			}),
		);
		if (result) {
			createdToken = text(result.token);
			await loadNpm();
		}
	}
	async function revokeToken(id: string) {
		await run(() => apiFetch<unknown>("/npm/tokens/" + id, { method: "DELETE" }));
		await loadNpm();
	}
	async function saveUpstream() {
		const pinned = upstreamPinned.split("\n").map((line) => line.trim()).filter((line) => line.length > 0);
		const result = await run(() =>
			apiFetch<unknown>("/npm/upstream", {
				method: "PUT",
				body: JSON.stringify({
					upstream_url: upstreamUrl,
					enabled: upstreamEnabled,
					max_cache_bytes: Number(upstreamMax) || 0,
					pinned_versions: pinned,
				}),
			}),
		);
		if (result) upstreamNote = "saved";
	}
	async function cleanupCache() {
		const result = await run(() => apiFetch<Row>("/npm/upstream/cleanup", { method: "POST", body: "{}" }));
		if (result) upstreamNote = "removed " + text(result.removed) + " entries, freed " + text(result.freed_bytes) + " bytes";
	}

	// Scans and screenshots
	let scanAppId = $state("");
	let scanImage = $state("");
	let scans = $state<Row[]>([]);
	let shotDeployment = $state("");
	let shotUrl = $state("");
	let shotSrc = $state("");
	let shotNote = $state("");

	async function runScan() {
		const result = await run(() =>
			apiFetch<Row>("/applications/" + scanAppId + "/scans", {
				method: "POST",
				body: JSON.stringify({ image: scanImage.trim() ? scanImage.trim() : null, deployment_id: null }),
			}),
		);
		if (result) await loadScans();
	}
	async function loadScans() {
		const result = await run(() => apiFetch<unknown>("/applications/" + scanAppId + "/scans"));
		if (result) scans = rows(result);
	}
	async function captureShot() {
		const result = await run(() =>
			apiFetch<Row>("/deployments/" + shotDeployment + "/screenshot", {
				method: "POST",
				body: JSON.stringify({ url: shotUrl.trim() ? shotUrl.trim() : null }),
			}),
		);
		if (result) shotNote = "screenshot " + text(result.status);
	}
	async function loadShot() {
		const result = await run(async () => {
			const res = await apiFetchRaw("/deployments/" + shotDeployment + "/screenshot");
			const blob = await res.blob();
			return URL.createObjectURL(blob);
		});
		if (result) shotSrc = result;
	}
	function summaryText(row: Row): string {
		const summary = row.summary;
		if (summary === null || typeof summary !== "object") return text(row.status);
		const record = summary as Row;
		return "critical " + text(record.critical) + ", high " + text(record.high) + ", medium " + text(record.medium) + ", low " + text(record.low);
	}

	// Credential checks
	let credType = $state("application");
	let credId = $state("");
	let findings = $state<Row[]>([]);

	async function scanCredentials() {
		const result = await run(() =>
			apiFetch<unknown>("/credential-checks", {
				method: "POST",
				body: JSON.stringify({ resource_type: credType, resource_id: credId }),
			}),
		);
		if (result) findings = rows(result);
	}
	async function verifyCredential(id: string) {
		const result = await run(() => apiFetch<unknown>("/credential-checks/" + id + "/verify", { method: "POST", body: "{}" }));
		if (result) await scanCredentials();
	}

	// Project groups
	let groupProject = $state("");
	let groups = $state<Row[]>([]);
	let groupName = $state("");
	let groupRepo = $state("");
	let groupBranch = $state("");
	let selectedGroup = $state("");
	let memberApp = $state("");
	let groupMembers = $state<Row[]>([]);
	let groupVarsText = $state("");
	let groupNote = $state("");

	async function loadGroups() {
		const result = await run(() => apiFetch<unknown>("/projects/" + groupProject + "/project-groups"));
		if (result) groups = rows(result);
	}
	async function createGroup() {
		const result = await run(() =>
			apiFetch<unknown>("/projects/" + groupProject + "/project-groups", {
				method: "POST",
				body: JSON.stringify({
					name: groupName,
					repository_url: groupRepo.trim() ? groupRepo.trim() : null,
					branch: groupBranch.trim() ? groupBranch.trim() : null,
					build_path: null,
				}),
			}),
		);
		if (result) await loadGroups();
	}
	async function openGroup() {
		const members = await run(() => apiFetch<unknown>("/project-groups/" + selectedGroup + "/members"));
		if (members) groupMembers = rows(members);
		const vars = await run(() => apiFetch<unknown>("/project-groups/" + selectedGroup + "/env-vars"));
		if (vars) {
			groupVarsText = rows(vars).map((row) => text(row.key) + "=" + text(row.value)).join("\n");
		}
	}
	async function addMember() {
		await run(() =>
			apiFetch<unknown>("/project-groups/" + selectedGroup + "/members", {
				method: "POST",
				body: JSON.stringify({ application_id: memberApp, apply_repository: true }),
			}),
		);
		await openGroup();
	}
	async function saveGroupVars() {
		const variables = groupVarsText.split("\n").filter((line) => line.trim().length > 0 && !line.trim().startsWith("#")).map((line) => {
			const at = line.indexOf("=");
			return {
				id: null,
				key: (at === -1 ? line : line.slice(0, at)).trim(),
				value: at === -1 ? "" : line.slice(at + 1),
				build_time: true,
				runtime: true,
				literal: false,
			};
		});
		const result = await run(() =>
			apiFetch<unknown>("/project-groups/" + selectedGroup + "/env-vars", {
				method: "PUT",
				body: JSON.stringify({ variables }),
			}),
		);
		if (result) groupNote = "saved; members are marked for a redeploy";
	}

	// Plugins
	let plugins = $state<Row[]>([]);
	let pluginName = $state("");
	let pluginVersion = $state("1.0.0");
	let pluginCommand = $state("");
	let pluginPermissions = $state("http:proxy");
	let pluginRoutes = $state("");

	async function loadPlugins() {
		const result = await run(() => apiFetch<unknown>("/plugins"));
		if (result) plugins = rows(result);
	}
	async function createPlugin() {
		const split = (value: string) => value.split(",").map((part) => part.trim()).filter((part) => part.length > 0);
		const result = await run(() =>
			apiFetch<unknown>("/plugins", {
				method: "POST",
				body: JSON.stringify({
					name: pluginName,
					version: pluginVersion,
					command: pluginCommand,
					working_dir: null,
					port: null,
					permissions: split(pluginPermissions),
					routes: split(pluginRoutes),
				}),
			}),
		);
		if (result) await loadPlugins();
	}
	async function pluginAction(id: string, action: string) {
		await run(() => apiFetch<unknown>("/plugins/" + id + "/" + action, { method: "POST", body: "{}" }));
		await loadPlugins();
	}
	async function deletePlugin(id: string) {
		await run(() => apiFetch<unknown>("/plugins/" + id, { method: "DELETE" }));
		await loadPlugins();
	}

	// Importers
	let importType = $state("kamal");
	let importBase = $state("");
	let importToken = $state("");
	let importContent = $state("");
	let importDeploy = $state(false);
	let importPlan = $state<Row | null>(null);
	let importResult = $state("");

	async function previewImport() {
		const result = await run(() =>
			apiFetch<Row>("/imports/preview", {
				method: "POST",
				body: JSON.stringify({
					source_type: importType,
					base_url: importBase,
					token: importToken,
					deploy: importDeploy,
					content: importContent ? importContent : null,
				}),
			}),
		);
		if (result) importPlan = result;
	}
	async function runImport() {
		const result = await run(() =>
			apiFetch<Row>("/imports", {
				method: "POST",
				body: JSON.stringify({
					source_type: importType,
					base_url: importBase,
					token: importToken,
					deploy: importDeploy,
					content: importContent ? importContent : null,
				}),
			}),
		);
		if (result) {
			importResult = "projects " + String(rows(result.projects).length) + ", applications " + String(rows(result.applications).length) + ", databases " + String(rows(result.databases).length) + ", skipped " + String(rows(result.skipped).length) + ", failures " + String(rows(result.failures).length);
		}
	}

	onMount(() => {
		void loadNpm();
		void loadPlugins();
	});
</script>

<div class="w-full space-y-4">
	<div>
		<h1 class="text-2xl font-semibold">Developer tools</h1>
		<p class="text-sm text-muted-foreground">The private npm registry, image scans, deployment screenshots, credential checks, project groups, plugins and importers.</p>
	</div>
	{#if error}<p role="alert" class="text-sm text-destructive">{error}</p>{/if}

	<Card>
		<CardHeader>
			<CardTitle>npm registry tokens</CardTitle>
			<CardDescription>Registry tokens for npm, pnpm, yarn and bun. A token is shown once, when it is made.</CardDescription>
		</CardHeader>
		<CardContent class="space-y-3">
			{#if createdToken}
				<div class="space-y-1">
					<Label for="created-token">New token (copy it now)</Label>
					<Input id="created-token" readonly value={createdToken} />
				</div>
			{/if}
			<div class="flex flex-wrap gap-2">
				<Input bind:value={tokenName} placeholder="name" />
				<select class="border rounded px-2" bind:value={tokenAccess} aria-label="access">
					<option value="read">read</option>
					<option value="write">write</option>
				</select>
				<Input bind:value={tokenPattern} placeholder="package pattern, empty is all" />
				<Button disabled={busy || !tokenName} onclick={() => void createToken()}>Make token</Button>
			</div>
			{#each npmTokens as token}
				<div class="flex items-center gap-2 text-sm">
					<span>{text(token.name)}</span>
					<Badge variant="secondary">{text(token.access)}</Badge>
					<span>{text(token.package_pattern)}</span>
					<Button variant="destructive" size="sm" disabled={busy} onclick={() => void revokeToken(text(token.id))}>Revoke</Button>
				</div>
			{/each}
			{#if npmPackages.length}
				<p class="text-sm font-medium">Published packages</p>
				{#each npmPackages as pkg}
					<p class="text-sm">{text(pkg.name)}: {rows(pkg.versions).map((v) => text(v)).join(", ")}</p>
				{/each}
			{/if}
		</CardContent>
	</Card>

	<Card>
		<CardHeader><CardTitle>npm upstream proxy</CardTitle></CardHeader>
		<CardContent class="space-y-3">
			<Label for="up-url">Upstream registry</Label>
			<Input id="up-url" bind:value={upstreamUrl} />
			<label class="flex items-center gap-2 text-sm">
				<input type="checkbox" bind:checked={upstreamEnabled} /> proxy enabled
			</label>
			<Label for="up-max">Cache bound in bytes</Label>
			<Input id="up-max" bind:value={upstreamMax} />
			<Label for="up-pinned">Pinned name@version, one per line</Label>
			<Textarea id="up-pinned" bind:value={upstreamPinned} rows={3} />
			<div class="flex gap-2">
				<Button disabled={busy} onclick={() => void saveUpstream()}>Save</Button>
				<Button variant="outline" disabled={busy} onclick={() => void cleanupCache()}>Clean cache</Button>
			</div>
			{#if upstreamNote}<p class="text-sm">{upstreamNote}</p>{/if}
		</CardContent>
	</Card>

	<Card>
		<CardHeader><CardTitle>Image scans</CardTitle></CardHeader>
		<CardContent class="space-y-3">
			<div class="flex flex-wrap gap-2">
				<Input bind:value={scanAppId} placeholder="application id" />
				<Input bind:value={scanImage} placeholder="image, empty uses the application image" />
				<Button disabled={busy || !scanAppId} onclick={() => void runScan()}>Scan now</Button>
				<Button variant="outline" disabled={busy || !scanAppId} onclick={() => void loadScans()}>List scans</Button>
			</div>
			{#each scans as scan}
				<p class="text-sm">{text(scan.image)} — {summaryText(scan)} <span class="text-muted-foreground">{text(scan.created_at)}</span></p>
			{/each}
		</CardContent>
	</Card>

	<Card>
		<CardHeader><CardTitle>Deployment screenshot</CardTitle></CardHeader>
		<CardContent class="space-y-3">
			<div class="flex flex-wrap gap-2">
				<Input bind:value={shotDeployment} placeholder="deployment id" />
				<Input bind:value={shotUrl} placeholder="url, empty uses the first domain" />
				<Button disabled={busy || !shotDeployment} onclick={() => void captureShot()}>Capture</Button>
				<Button variant="outline" disabled={busy || !shotDeployment} onclick={() => void loadShot()}>Show stored</Button>
			</div>
			{#if shotNote}<p class="text-sm">{shotNote}</p>{/if}
			{#if shotSrc}<img src={shotSrc} alt="deployment screenshot" class="max-w-full border" />{/if}
		</CardContent>
	</Card>

	<Card>
		<CardHeader>
			<CardTitle>Credential checks</CardTitle>
			<CardDescription>Detection is offline and makes no network request. Verify checks one finding, on your ask.</CardDescription>
		</CardHeader>
		<CardContent class="space-y-3">
			<div class="flex flex-wrap gap-2">
				<select class="border rounded px-2" bind:value={credType} aria-label="resource type">
					<option value="application">application</option>
					<option value="compose">compose</option>
					<option value="project_group">project group</option>
					<option value="organization">organization</option>
				</select>
				<Input bind:value={credId} placeholder="resource id" />
				<Button disabled={busy || !credId} onclick={() => void scanCredentials()}>Scan credentials</Button>
			</div>
			{#each findings as finding}
				<div class="flex flex-wrap items-center gap-2 text-sm">
					<span>{text(finding.env_key)}</span>
					<Badge variant="secondary">{text(finding.kind)}</Badge>
					<span>{text(finding.confidence)} · {text(finding.value_preview)}</span>
					<Badge variant="outline">{text(finding.verified_status)}</Badge>
					<Button variant="outline" size="sm" disabled={busy} onclick={() => void verifyCredential(text(finding.id))}>Verify</Button>
				</div>
			{/each}
		</CardContent>
	</Card>

	<Card>
		<CardHeader><CardTitle>Project groups</CardTitle></CardHeader>
		<CardContent class="space-y-3">
			<div class="flex flex-wrap gap-2">
				<Input bind:value={groupProject} placeholder="project id" />
				<Button disabled={busy || !groupProject} onclick={() => void loadGroups()}>Load groups</Button>
			</div>
			<div class="flex flex-wrap gap-2">
				<Input bind:value={groupName} placeholder="group name" />
				<Input bind:value={groupRepo} placeholder="repository url" />
				<Input bind:value={groupBranch} placeholder="branch" />
				<Button disabled={busy || !groupProject || !groupName} onclick={() => void createGroup()}>Make group</Button>
			</div>
			{#each groups as group}
				<div class="flex items-center gap-2 text-sm">
					<Button variant={selectedGroup === text(group.id) ? "default" : "outline"} onclick={() => { selectedGroup = text(group.id); void openGroup(); }}>{text(group.name)}</Button>
					<span class="text-muted-foreground">{text(group.repository_url)}</span>
				</div>
			{/each}
			{#if selectedGroup}
				<div class="flex flex-wrap gap-2">
					<Input bind:value={memberApp} placeholder="application id to add" />
					<Button disabled={busy || !memberApp} onclick={() => void addMember()}>Add member</Button>
				</div>
				{#each groupMembers as member}<p class="text-sm">{text(member.name)}</p>{/each}
				<Label for="group-vars">Shared variables, one KEY=value per line</Label>
				<Textarea id="group-vars" bind:value={groupVarsText} rows={4} />
				<Button disabled={busy} onclick={() => void saveGroupVars()}>Save variables</Button>
				{#if groupNote}<p class="text-sm">{groupNote}</p>{/if}
			{/if}
		</CardContent>
	</Card>

	<Card>
		<CardHeader><CardTitle>Plugins</CardTitle></CardHeader>
		<CardContent class="space-y-3">
			{#each plugins as plugin}
				<div class="flex flex-wrap items-center gap-2 text-sm">
					<span>{text(plugin.name)}</span>
					<Badge variant="secondary">{text(plugin.status)}</Badge>
					<span class="text-muted-foreground">{text(plugin.permissions)}</span>
					<Button variant="outline" size="sm" disabled={busy} onclick={() => void pluginAction(text(plugin.id), "start")}>Start</Button>
					<Button variant="outline" size="sm" disabled={busy} onclick={() => void pluginAction(text(plugin.id), "stop")}>Stop</Button>
					<Button variant="destructive" size="sm" disabled={busy} onclick={() => void deletePlugin(text(plugin.id))}>Delete</Button>
				</div>
			{/each}
			<div class="grid gap-2">
				<Input bind:value={pluginName} placeholder="name" />
				<Input bind:value={pluginVersion} placeholder="version" />
				<Input bind:value={pluginCommand} placeholder="command, for example python3 /path/plugin.py" />
				<Input bind:value={pluginPermissions} placeholder="permissions, comma separated" />
				<Input bind:value={pluginRoutes} placeholder="routes, comma separated" />
				<Button disabled={busy || !pluginName || !pluginCommand} onclick={() => void createPlugin()}>Register plugin</Button>
			</div>
		</CardContent>
	</Card>

	<Card>
		<CardHeader>
			<CardTitle>Import from another platform</CardTitle>
			<CardDescription>Preview first: the plan lists everything that would be created and every setting that would not carry over.</CardDescription>
		</CardHeader>
		<CardContent class="space-y-3">
			<select class="border rounded px-2" bind:value={importType} aria-label="source type">
				<option value="kamal">Kamal (pasted config)</option>
				<option value="kubernetes">Kubernetes (pasted manifests)</option>
				<option value="docker">Docker (pasted compose or inspect)</option>
				<option value="caprover">CapRover (API)</option>
				<option value="portainer">Portainer (API)</option>
				<option value="legacy">Dokploy (API)</option>
				<option value="coolify">Coolify (API)</option>
			</select>
			<Input bind:value={importBase} placeholder="base url (API sources)" />
			<Input bind:value={importToken} type="password" placeholder="source token (never stored)" />
			<Label for="import-content">Pasted content for file sources</Label>
			<Textarea id="import-content" bind:value={importContent} rows={6} />
			<label class="flex items-center gap-2 text-sm">
				<input type="checkbox" bind:checked={importDeploy} /> deploy what imports
			</label>
			<div class="flex gap-2">
				<Button variant="outline" disabled={busy} onclick={() => void previewImport()}>Preview</Button>
				<Button disabled={busy} onclick={() => void runImport()}>Import</Button>
			</div>
			{#if importPlan}
				{#each rows(importPlan.projects) as project}
					<p class="text-sm font-medium">{text(project.name)}</p>
					{#each rows(project.applications) as app}<p class="text-sm">app {text(app.name)}</p>{/each}
					{#each rows(project.databases) as db}<p class="text-sm">db {text(db.name)} ({text(db.kind)})</p>{/each}
				{/each}
				{#each rows(importPlan.skipped) as item}
					<p class="text-sm text-muted-foreground">skipped {text(item.path)}: {text(item.reason)}</p>
				{/each}
			{/if}
			{#if importResult}<p class="text-sm">{importResult}</p>{/if}
		</CardContent>
	</Card>
</div>
