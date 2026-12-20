<script lang="ts">
	import { untrack } from "svelte";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import type { Schema } from "$lib/api/generated";
	import {
		CLOUD_PROVIDERS,
		cloudProvidersApi,
		organizationsApi,
		sshKeysApi,
		type CloudImage,
		type CloudRegion,
		type CloudServerSize,
	} from "$lib/api/client";
	import JobLog from "$lib/components/shared/JobLog.svelte";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import SettingsForm from "$lib/components/shared/SettingsForm.svelte";
	import TypedConfirm from "$lib/components/shared/TypedConfirm.svelte";
	import { Button } from "$lib/components/ui/button";

	// The tokens of the cloud providers, the cloud-init scripts, and the form that makes a server
	// at a provider. `oncreated` names the server that was made, for the page to show.
	let { oncreated }: { oncreated?: (serverId: string) => void } = $props();

	type Token = Schema<"TokenResponse">;
	type ScriptSummary = Schema<"ScriptSummary">;
	type Script = Schema<"ScriptResponse">;

	const section = "flex flex-col gap-3 rounded-lg border p-4";
	const alert = "text-sm text-destructive";

	// A provider token, cloud-init script and server belong to the caller's organization.
	const organizations = useQuery(() => organizationsApi.list());
	const organizationId = $derived(organizations.data?.[0]?.id ?? "default");

	// ── The tokens ───────────────────────────────────────────────────────

	const tokens = useQuery(() => cloudProvidersApi.tokens());
	const tokenColumns: Column<Token>[] = [
		{ label: "Name", value: (row) => row.name },
		{ label: "Provider", value: (row) => row.provider },
		{ label: "Accepted by the provider", value: (row) => row.validated_at },
	];

	type TokenValues = { name: string; provider: string; token: string };
	const emptyToken: TokenValues = { name: "", provider: "", token: "" };
	let tokenValues = $state<TokenValues>({ ...emptyToken });
	const tokenFields: Field<TokenValues>[] = [
		{ kind: "text", name: "name", label: "Name", required: true, placeholder: "Hetzner, production" },
		{ kind: "select", name: "provider", label: "Provider", required: true, placeholder: "Choose a provider", options: CLOUD_PROVIDERS },
		{
			kind: "secret",
			name: "token",
			label: "Token",
			required: true,
			help: "Stored encrypted and never sent back. Its provider is asked of it before it is stored.",
		},
	];
	const createTokenMut = useMutation(
		(values: TokenValues) =>
			cloudProvidersApi.createToken({
				name: values.name.trim(),
				provider: values.provider,
				token: values.token,
				organization_id: organizationId,
			}),
		{
			onSuccess: () => {
				tokenValues = { ...emptyToken };
				void tokens.refetch();
			},
		},
	);

	const validateMut = useMutation((token: Token) => cloudProvidersApi.validateToken(token.id), {
		onSuccess: () => void tokens.refetch(),
	});

	// The form that edits a token: its name, and a token that replaces the one stored.
	let editingToken = $state<Token | null>(null);
	type TokenEditValues = { name: string; token: string };
	const tokenEditFields: Field<TokenEditValues>[] = [
		{ kind: "text", name: "name", label: "Name", required: true },
		{
			kind: "secret",
			name: "token",
			label: "A new token",
			help: "Left empty, the token stored stays. Given, its provider is asked of it first.",
		},
	];

	// ── The cloud-init scripts ───────────────────────────────────────────

	const scripts = useQuery(() => cloudProvidersApi.initScripts());
	const scriptColumns: Column<ScriptSummary>[] = [
		{ label: "Name", value: (row) => row.name },
		{ label: "Created", value: (row) => row.created_at },
	];

	type ScriptValues = { name: string; script: string };
	const emptyScript: ScriptValues = { name: "", script: "" };
	let scriptValues = $state<ScriptValues>({ ...emptyScript });
	const scriptFields: Field<ScriptValues>[] = [
		{ kind: "text", name: "name", label: "Name", required: true },
		{
			kind: "code",
			name: "script",
			label: "Script",
			required: true,
			placeholder: "#!/bin/sh\nset -e\napt-get install -y curl",
			help: "A script that starts with #!, or a cloud-config: #cloud-config with YAML under it. At most 32 KiB; stored encrypted.",
		},
	];
	const createScriptMut = useMutation(
		(values: ScriptValues) =>
			cloudProvidersApi.createInitScript({ name: values.name.trim(), script: values.script, organization_id: organizationId }),
		{
			onSuccess: () => {
				scriptValues = { ...emptyScript };
				void scripts.refetch();
			},
		},
	);
	// The list sends no script, so the one that is edited is read alone.
	let editingScript = $state<Script | null>(null);
	const readScriptMut = useMutation((summary: ScriptSummary) => cloudProvidersApi.getInitScript(summary.id), {
		onSuccess: (script) => {
			editingScript = script;
		},
	});

	// ── What waits for its text to be typed ──────────────────────────────

	let armed = $state<{ kind: "token"; token: Token } | { kind: "script"; script: ScriptSummary } | null>(null);
	const deleteTokenMut = useMutation((token: Token) => cloudProvidersApi.deleteToken(token.id), {
		onSuccess: () => {
			armed = null;
			void tokens.refetch();
		},
	});
	const deleteScriptMut = useMutation((script: ScriptSummary) => cloudProvidersApi.deleteInitScript(script.id), {
		onSuccess: () => {
			armed = null;
			void scripts.refetch();
		},
	});
	const armedView = $derived.by(() => {
		const chosen = armed;
		if (!chosen) return null;
		if (chosen.kind === "token") {
			const token = chosen.token;
			return {
				title: `Delete the token ${token.name}?`,
				description: `${token.provider} is no longer reached through it from here. A token that made a server is refused until that server is deleted.`,
				expected: token.name,
				label: "Delete",
				busy: deleteTokenMut.isPending,
				error: deleteTokenMut.error,
				run: () => deleteTokenMut.mutate(token),
			};
		}
		const script = chosen.script;
		return {
			title: `Delete the cloud-init script ${script.name}?`,
			description: "A server made with it keeps what it did; a new server can no longer be given it.",
			expected: script.name,
			label: "Delete",
			busy: deleteScriptMut.isPending,
			error: deleteScriptMut.error,
			run: () => deleteScriptMut.mutate(script),
		};
	});

	// ── Create a server at a provider ────────────────────────────────────

	const sshKeys = useQuery(() => sshKeysApi.list());

	type CreateValues = {
		name: string;
		token_id: string;
		region: string;
		size: string;
		image: string;
		ssh_key_id: string;
		server_type: string;
		runtime_target: string;
		cloud_init_script_id: string;
		port: number | null;
	};
	const emptyCreate: CreateValues = {
		name: "",
		token_id: "",
		region: "",
		size: "",
		image: "",
		ssh_key_id: "",
		server_type: "deploy",
		runtime_target: "",
		cloud_init_script_id: "",
		port: null,
	};
	let createValues = $state<CreateValues>({ ...emptyCreate });

	// What can be ordered comes from the provider, through the chosen token; the sizes from the region too.
	let regions = $state<CloudRegion[]>([]);
	let images = $state<CloudImage[]>([]);
	let sizes = $state<CloudServerSize[]>([]);
	const regionsMut = useMutation((tokenId: string) => cloudProvidersApi.regions(tokenId), {
		onSuccess: (list) => {
			regions = list;
		},
	});
	const imagesMut = useMutation((tokenId: string) => cloudProvidersApi.images(tokenId), {
		onSuccess: (list) => {
			images = list;
		},
	});
	const sizesMut = useMutation(
		(order: { tokenId: string; region: string }) => cloudProvidersApi.sizes(order.tokenId, order.region),
		{
			onSuccess: (list) => {
				sizes = list;
			},
		},
	);

	// Another token orders in other places, so what was chosen under the last one is cleared with its lists.
	$effect(() => {
		const tokenId = createValues.token_id;
		untrack(() => {
			regionsMut.reset();
			imagesMut.reset();
			sizesMut.reset();
			regions = [];
			images = [];
			sizes = [];
			createValues.region = "";
			createValues.size = "";
			createValues.image = "";
			if (tokenId) {
				regionsMut.mutate(tokenId);
				imagesMut.mutate(tokenId);
			}
		});
	});
	$effect(() => {
		const { token_id: tokenId, region } = createValues;
		untrack(() => {
			if (tokenId && region) sizesMut.mutate({ tokenId, region });
		});
	});

	const gib = (mb: number) => (mb % 1024 === 0 ? `${mb / 1024}` : (mb / 1024).toFixed(1));
	const waiting = (what: string) => (createValues.token_id ? `Choose a ${what}` : "Choose a token first");
	const createFields = $derived<Field<CreateValues>[]>(
		[
			{
				kind: "text",
				name: "name",
				label: "Name",
				required: true,
				placeholder: "web-1",
				help: "A hostname: letters, digits, hyphens and dots. The provider names the server by it.",
			},
			{
				kind: "select",
				name: "token_id",
				label: "Provider token",
				required: true,
				placeholder: "Choose a token",
				options: (tokens.data ?? []).map((token) => ({ value: token.id, label: `${token.name} (${token.provider})` })),
			},
			{
				kind: "select",
				name: "ssh_key_id",
				label: "SSH key of Oxploy",
				required: true,
				placeholder: "Choose a key",
				options: (sshKeys.data ?? []).map((key) => ({ value: key.id, label: key.name })),
				help: "Its public half is put on the account of the provider, and Oxploy logs in with it.",
			},
			{
				kind: "select",
				name: "region",
				label: "Region",
				required: true,
				placeholder: waiting("region"),
				options: regions.map((region) => ({ value: region.name, label: `${region.name} (${region.city}, ${region.country})` })),
			},
			{
				kind: "select",
				name: "size",
				label: "Size",
				required: true,
				placeholder: createValues.token_id && createValues.region ? "Choose a size" : waiting("size"),
				options: sizes.map((size) => ({
					value: size.name,
					label: `${size.name}: ${size.cores} cores, ${gib(size.memory_mb)} GiB, ${size.disk_gb} GB (${size.architecture})`,
				})),
			},
			{
				kind: "select",
				name: "image",
				label: "Image",
				required: true,
				placeholder: waiting("image"),
				options: images.map((image) => ({
					value: image.name,
					label: `${image.name} (${image.os}${image.version ? ` ${image.version}` : ""}, ${image.architecture})`,
				})),
			},
			{
				kind: "select",
				name: "server_type",
				label: "Role",
				options: [
					{ value: "deploy", label: "Deploy: applications run on it" },
					{ value: "build", label: "Build: builds run on it" },
				],
			},
			{
				kind: "select",
				name: "runtime_target",
				label: "Runtime",
				placeholder: "Swarm",
				options: [{ value: "standalone", label: "Standalone Docker" }],
			},
			{
				kind: "select",
				name: "cloud_init_script_id",
				label: "Cloud-init script",
				placeholder: "None",
				options: (scripts.data ?? []).map((script) => ({ value: script.id, label: script.name })),
				help: "Runs as the server starts. Hostinger runs a script alone, not a cloud-config.",
			},
			{ kind: "number", name: "port", label: "Port SSH answers on", min: 1, max: 65535, placeholder: "22" },
		],
	);

	// The provider is asked first that the region, the size and the image can be ordered; then the making of the
	// server is put on the queue.
	let createdJob = $state<{ id: string; serverId: string; name: string } | null>(null);
	const createMut = useMutation(
		(values: CreateValues) =>
			cloudProvidersApi.createServer({
				name: values.name.trim(),
				token_id: values.token_id,
				region: values.region,
				size: values.size,
				image: values.image,
				ssh_key_id: values.ssh_key_id,
				server_type: values.server_type,
				organization_id: organizationId,
				runtime_target: values.runtime_target || null,
				cloud_init_script_id: values.cloud_init_script_id || null,
				port: values.port ?? null,
			}),
		{
			onSuccess: (answer) => {
				createdJob = { id: answer.job_id, serverId: answer.server.id, name: answer.server.name };
				createValues = { ...emptyCreate };
				oncreated?.(answer.server.id);
			},
		},
	);
</script>

<section class={section} aria-labelledby="cloud-tokens">
	<h2 id="cloud-tokens" class="text-sm font-semibold">Provider tokens</h2>
	<p class="text-sm text-muted-foreground">
		A token reaches an account at a cloud provider. Through it a server is ordered, and a provider is never asked without one.
	</p>
	<ResourceTable
		columns={tokenColumns}
		rows={tokens.data}
		loading={tokens.isLoading}
		error={tokens.error}
		emptyText="No provider token yet."
		onRetry={() => tokens.refetch()}
	>
		{#snippet actions(token)}
			<Button variant="ghost" size="sm" disabled={validateMut.isPending} onclick={() => { validateMut.reset(); validateMut.mutate(token); }}>
				Validate
			</Button>
			<Button variant="ghost" size="sm" onclick={() => { editingToken = token; }}>
				Edit
			</Button>
			<Button
				variant="ghost"
				size="sm"
				class="text-destructive hover:text-destructive"
				onclick={() => { deleteTokenMut.reset(); armed = { kind: "token", token }; }}
				aria-label="Delete the token {token.name}"
			>
				Delete
			</Button>
		{/snippet}
	</ResourceTable>
	{#if validateMut.isSuccess}
		<p role="status" class="text-sm text-muted-foreground">The provider accepted the token.</p>
	{:else if validateMut.error}
		<p role="alert" class={alert}>{validateMut.error}</p>
	{/if}
	{#if editingToken}
		{@const token = editingToken}
		<SettingsForm
			title="Edit {token.name}"
			fields={tokenEditFields}
			resource={token}
			read={(resource) => ({ name: resource.name, token: "" })}
			write={(values) =>
				cloudProvidersApi.updateToken(token.id, { name: values.name.trim(), ...(values.token.trim() ? { token: values.token.trim() } : {}) })}
			onSaved={(stored) => {
				editingToken = stored;
				void tokens.refetch();
			}}
		/>
		<Button variant="outline" size="sm" onclick={() => (editingToken = null)}>Done</Button>
	{/if}
	<ResourceForm
		title="Add a token"
		class="max-w-md"
		fields={tokenFields}
		bind:values={tokenValues}
		submitLabel="Add token"
		pendingLabel="Asking the provider…"
		pending={createTokenMut.isPending}
		error={createTokenMut.error}
		fieldErrors={createTokenMut.fields}
		onsubmit={() => createTokenMut.mutate(tokenValues)}
	/>
</section>

<section class={section} aria-labelledby="cloud-init-scripts">
	<h2 id="cloud-init-scripts" class="text-sm font-semibold">Cloud-init scripts</h2>
	<p class="text-sm text-muted-foreground">What a new server runs as it starts.</p>
	<ResourceTable
		columns={scriptColumns}
		rows={scripts.data}
		loading={scripts.isLoading}
		error={scripts.error}
		emptyText="No cloud-init script yet."
		onRetry={() => scripts.refetch()}
	>
		{#snippet actions(script)}
			<Button variant="ghost" size="sm" disabled={readScriptMut.isPending} onclick={() => readScriptMut.mutate(script)}>
				Edit
			</Button>
			<Button
				variant="ghost"
				size="sm"
				class="text-destructive hover:text-destructive"
				onclick={() => { deleteScriptMut.reset(); armed = { kind: "script", script }; }}
				aria-label="Delete the script {script.name}"
			>
				Delete
			</Button>
		{/snippet}
	</ResourceTable>
	{#if readScriptMut.error}
		<p role="alert" class={alert}>{readScriptMut.error}</p>
	{/if}
	{#if editingScript}
		{@const script = editingScript}
		<SettingsForm
			title="Edit {script.name}"
			fields={scriptFields}
			resource={script}
			read={(resource) => ({ name: resource.name, script: resource.script })}
			write={(values) => cloudProvidersApi.updateInitScript(script.id, { name: values.name.trim(), script: values.script })}
			onSaved={(stored) => {
				editingScript = stored;
				void scripts.refetch();
			}}
		/>
		<Button variant="outline" size="sm" onclick={() => (editingScript = null)}>Done</Button>
	{/if}
	<ResourceForm
		title="Add a script"
		class="max-w-md"
		fields={scriptFields}
		bind:values={scriptValues}
		submitLabel="Add script"
		pending={createScriptMut.isPending}
		error={createScriptMut.error}
		fieldErrors={createScriptMut.fields}
		onsubmit={() => createScriptMut.mutate(scriptValues)}
	/>
</section>

<section class={section} aria-labelledby="cloud-create">
	<h2 id="cloud-create" class="text-sm font-semibold">Create a server at a provider</h2>
	<p class="text-sm text-muted-foreground">
		The provider is asked that the region, the size and the image can be ordered. Then the server is made, waited for and provisioned, and its log streams here.
	</p>
	<ResourceForm
		class="max-w-md"
		fields={createFields}
		bind:values={createValues}
		submitLabel="Create server"
		pendingLabel="Ordering…"
		pending={createMut.isPending}
		error={createMut.error}
		fieldErrors={createMut.fields}
		onsubmit={() => createMut.mutate(createValues)}
	/>
	{#if regionsMut.error || imagesMut.error || sizesMut.error}
		<p role="alert" class={alert}>{regionsMut.error ?? imagesMut.error ?? sizesMut.error}</p>
	{/if}
	{#if createdJob}
		{@const job = createdJob}
		{#key job.id}
			<JobLog title="Making {job.name} one of Oxploy's" read={() => cloudProvidersApi.provisionLog(job.serverId, job.id)} />
		{/key}
	{/if}
</section>

<TypedConfirm
	open={armed !== null}
	title={armedView?.title ?? ""}
	description={armedView?.description ?? ""}
	expected={armedView?.expected ?? ""}
	confirmLabel={armedView?.label ?? "Confirm"}
	pending={armedView?.busy ?? false}
	error={armedView?.error ?? null}
	onconfirm={() => armedView?.run()}
	onopenchange={(open) => {
		if (!open) armed = null;
	}}
/>
