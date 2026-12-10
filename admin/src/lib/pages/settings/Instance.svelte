<script lang="ts">
	import { instanceSettingsApi, type InstanceSettings, type ServerSettings } from "$lib/api/client";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import Switch from "$lib/components/shared/Switch.svelte";
	import { Card } from "$lib/components/ui/card";

	// The settings of the whole instance that no other page holds (PLT-019, RUN-026, RUN-033, SRV-024,
	// APP-008, SRC-006): the timezone, the limits, and what is allowed. Each form is one request.
	const settings = useQuery(() => instanceSettingsApi.settings());
	const registration = useQuery(() => instanceSettingsApi.registration());
	const mcpWrites = useQuery(() => instanceSettingsApi.mcpWrites());
	const allowlist = useQuery(() => instanceSettingsApi.apiIpAllowlist());
	const queueLimit = useQuery(() => instanceSettingsApi.deploymentQueueLimit());

	const limitsFields: Field<InstanceSettings>[] = [
		{
			kind: "text",
			name: "instance_timezone",
			label: "Timezone",
			required: true,
			help: "An IANA name, such as Europe/Berlin or UTC. Cron schedules run in it and times are shown in it.",
		},
		{
			kind: "number",
			name: "max_restart_count",
			label: "Restarts before a resource is stopped",
			min: 0,
			required: true,
			help: "How many times a resource may restart on its own before it is stopped and the channels are told. 0 never stops it.",
		},
		{
			kind: "number",
			name: "max_upload_size_mb",
			label: "Largest upload of an application (MiB)",
			min: 1,
			required: true,
		},
		{
			kind: "number",
			name: "rollback_retention_count",
			label: "Rollback snapshots kept per application",
			min: 1,
			required: true,
		},
		{
			kind: "toggle",
			name: "allow_privileged_container_options",
			label: "Allow privileged run options",
			help: "Lets the run options of an application include --privileged, --device, the namespaces of the host and dangerous capabilities.",
		},
		{
			kind: "toggle",
			name: "remote_servers_only",
			label: "Remote servers only",
			help: "Nothing deploys to the host the panel itself runs on. What is already there keeps running.",
		},
	];

	function readLimits(saved: ServerSettings): InstanceSettings {
		return {
			instance_timezone: saved.instance_timezone,
			allow_privileged_container_options: saved.allow_privileged_container_options,
			max_restart_count: saved.max_restart_count,
			max_upload_size_mb: saved.max_upload_size_mb,
			rollback_retention_count: saved.rollback_retention_count,
			remote_servers_only: saved.remote_servers_only,
		};
	}

	// The limits are read once per answer, so that a refetch does not discard what was typed here.
	let limitsValues = $state<InstanceSettings | null>(null);
	$effect(() => {
		if (settings.data && limitsValues === null) limitsValues = readLimits(settings.data);
	});

	const saveLimits = useMutation(
		(typed: InstanceSettings) => instanceSettingsApi.saveSettings(typed),
		{
			onSuccess: (stored) => {
				limitsValues = readLimits(stored);
			},
		},
	);

	const setRegistration = useMutation((enabled: boolean) => instanceSettingsApi.setRegistration(enabled), {
		onSuccess: () => registration.refetch(),
	});
	const setMcpWrites = useMutation((enabled: boolean) => instanceSettingsApi.setMcpWrites(enabled), {
		onSuccess: () => mcpWrites.refetch(),
	});

	type QueueValues = { deployment_queue_limit: number };
	const queueFields: Field<QueueValues>[] = [
		{
			kind: "number",
			name: "deployment_queue_limit",
			label: "Build jobs that may wait, per server",
			min: 1,
			max: 10_000,
			required: true,
			help: "The default of every server: one build job more is refused while the queue is this long.",
		},
	];
	let queueValues = $state<QueueValues | null>(null);
	$effect(() => {
		if (queueLimit.data && queueValues === null) {
			queueValues = { deployment_queue_limit: queueLimit.data.deployment_queue_limit };
		}
	});
	const saveQueueLimit = useMutation(
		(typed: QueueValues) => instanceSettingsApi.setDeploymentQueueLimit(typed.deployment_queue_limit),
		{ onSuccess: (stored) => (queueValues = { deployment_queue_limit: stored.deployment_queue_limit }) },
	);

	type AllowlistValues = { allowed_ips: string[] };
	const allowlistFields: Field<AllowlistValues>[] = [
		{
			kind: "list",
			name: "allowed_ips",
			label: "Allowed addresses",
			placeholder: "203.0.113.7\n198.51.100.0/24",
			help: "One address or CIDR range a line. An API token is refused from any other address. Leave every line out to allow every address.",
		},
	];
	let allowlistValues = $state<AllowlistValues>({ allowed_ips: [] });
	$effect(() => {
		if (allowlist.data) allowlistValues = { allowed_ips: [...allowlist.data.allowed_ips] };
	});
	const saveAllowlist = useMutation(
		(typed: AllowlistValues) => instanceSettingsApi.setApiIpAllowlist(typed.allowed_ips.map((ip) => ip.trim()).filter(Boolean)),
		{ onSuccess: () => allowlist.refetch() },
	);

</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6">
			<div class="flex flex-col gap-1">
				<h1 class="text-2xl font-semibold tracking-tight">Instance</h1>
				<p class="text-sm text-muted-foreground">The timezone, the limits and what the panel allows.</p>
			</div>

			<div class="flex flex-col gap-6 max-w-2xl">
				{#if limitsValues}
					<ResourceForm
						fields={limitsFields}
						bind:values={limitsValues}
						title="Timezone and limits"
						submitLabel="Save"
						pending={saveLimits.isPending}
						error={saveLimits.error}
						fieldErrors={saveLimits.fields}
						onsubmit={(typed) => saveLimits.mutate(typed)}
					/>
				{:else if settings.error}
					<p role="alert" class="text-sm text-destructive">{settings.error}</p>
				{:else}
					<p role="status" class="text-sm text-muted-foreground">Loading…</p>
				{/if}

				{#if registration.error}
					<p role="alert" class="text-sm text-destructive">{registration.error}</p>
				{:else if registration.data}
					<Switch
						label="Public sign-up"
						description="Anyone may make an account. Invitations are accepted either way, and so is the first administrator."
						on={registration.data.enabled}
						disabled={setRegistration.isPending}
						onchange={(value) => setRegistration.mutate(value)}
					/>
					{#if setRegistration.error}
						<p role="alert" class="text-sm text-destructive">{setRegistration.error}</p>
					{/if}
				{/if}

				{#if mcpWrites.error}
					<p role="alert" class="text-sm text-destructive">{mcpWrites.error}</p>
				{:else if mcpWrites.data}
					<Switch
						label="MCP writes"
						description="A client of the MCP server may call a tool that writes, with a token that has the write scope."
						on={mcpWrites.data.is_mcp_write_enabled}
						disabled={setMcpWrites.isPending}
						onchange={(value) => setMcpWrites.mutate(value)}
					/>
					{#if setMcpWrites.error}
						<p role="alert" class="text-sm text-destructive">{setMcpWrites.error}</p>
					{/if}
				{/if}

				{#if queueLimit.error}
					<p role="alert" class="text-sm text-destructive">{queueLimit.error}</p>
				{:else if queueValues}
					<ResourceForm
						fields={queueFields}
						bind:values={queueValues}
						title="Deployment queue"
						submitLabel="Save limit"
						pending={saveQueueLimit.isPending}
						error={saveQueueLimit.error}
						fieldErrors={saveQueueLimit.fields}
						onsubmit={(typed) => saveQueueLimit.mutate(typed)}
					/>
				{/if}

				{#if allowlist.error}
					<p role="alert" class="text-sm text-destructive">{allowlist.error}</p>
				{:else if allowlist.data}
					<ResourceForm
						fields={allowlistFields}
						bind:values={allowlistValues}
						title="Addresses API tokens may be used from"
						submitLabel="Save addresses"
						pending={saveAllowlist.isPending}
						error={saveAllowlist.error}
						fieldErrors={saveAllowlist.fields}
						onsubmit={(typed) => saveAllowlist.mutate(typed)}
					/>
				{/if}
			</div>
		</div>
	</Card>
</div>
