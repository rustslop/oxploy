<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import type { Schema } from "$lib/api/generated";
	import { CheckCircle2, Minus, XCircle } from "lucide-svelte";
	import {
		cloudProvidersApi,
		serverSecurityApi,
		serversApi,
		type ActiveSession,
		type AuthorizedKey,
		type AutomaticSecurityUpdates,
		type ExposedPort,
		type Fail2banBan,
		type Fail2banConfig,
		type Fail2banJail,
		type PendingUpdate,
		type PendingUpdates,
		type ServerCheck,
		type ServerCloud,
		type ServerSecurityAudit,
		type ServerValidation,
		type SshSettings,
	} from "$lib/api/client";
	import JobLog from "$lib/components/shared/JobLog.svelte";
	import ServerAgent from "$lib/components/shared/ServerAgent.svelte";
	import ServerTraffic from "$lib/components/shared/ServerTraffic.svelte";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import SettingsForm from "$lib/components/shared/SettingsForm.svelte";
	import TypedConfirm from "$lib/components/shared/TypedConfirm.svelte";
	import { Button } from "$lib/components/ui/button";
	import {
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
		Dialog,
	} from "$lib/components/ui/dialog";
	import { Label } from "$lib/components/ui/label";

	// The validation, the security tools and the patching of one server, and what its cloud
	// provider says of it. The page mounts it again for each server, so nothing read for
	// another server is shown here.
	let { serverId, name, local, cloud }: { serverId: string; name: string; local: boolean; cloud: boolean } = $props();

	const section = "flex flex-col gap-3 rounded-lg border p-4";
	const list = "grid gap-x-6 gap-y-1 text-sm sm:grid-cols-[auto_1fr]";
	const alert = "text-sm text-destructive";

	// ── Validation ───────────────────────────────────────────────────────

	const CHECK_LABELS: Record<string, string> = {
		ssh: "SSH",
		sudo: "sudo",
		docker_version: "Docker",
		docker_group: "Docker group",
		swarm: "Swarm",
		network: "Network",
		directories: "Directories",
		builders: "Builders",
		disk: "Disk",
		memory: "Memory",
		rclone: "rclone",
	};
	const notChecked = (check: ServerCheck) => !check.passed && check.detail.startsWith("not checked");

	let validation = $state<ServerValidation | null>(null);
	const validateMut = useMutation((_v: void) => serversApi.validate(serverId), {
		onSuccess: (report) => {
			validation = report;
		},
	});

	// The audit of SRV-005, on request as well.
	let audit = $state<ServerSecurityAudit | null>(null);
	const auditMut = useMutation((_v: void) => serversApi.securityAudit(serverId), {
		onSuccess: (report) => {
			audit = report;
		},
	});

	type CheckRow = ServerCheck & { id: string };
	const checkRows = $derived<CheckRow[] | null>(
		validation?.checks.map((check, index) => ({ ...check, id: `${index}:${check.name}` })) ?? null,
	);
	const checkColumns: Column<CheckRow>[] = [
		{ label: "Check", value: (row) => CHECK_LABELS[row.name] ?? row.name },
		{
			label: "Result",
			value: (row) => (row.passed ? "Passed" : notChecked(row) ? "Not checked" : "Failed"),
			icon: (row) => (row.passed ? CheckCircle2 : notChecked(row) ? Minus : XCircle),
		},
		{ label: "What it saw", value: (row) => row.detail },
	];

	// ── At the cloud provider ────────────────────────────────────────────

	const atProvider = useQuery((): Promise<ServerCloud | null> =>
		cloud ? cloudProvidersApi.serverCloud(serverId) : Promise.resolve(null),
	);
	let provisionJob = $state<string | null>(null);
	const retryMut = useMutation((_v: void) => cloudProvidersApi.retryProvision(serverId), {
		onSuccess: (job) => {
			provisionJob = job.job_id;
		},
	});

	// ── fail2ban ─────────────────────────────────────────────────────────

	const fail2ban = useQuery(() => serverSecurityApi.fail2ban(serverId));
	type Fail2banResource = { id: string; config: Fail2banConfig };
	const fail2banResource = $derived<Fail2banResource | null>(
		fail2ban.data ? { id: serverId, config: fail2ban.data.config } : null,
	);
	const fail2banFields: Field<Fail2banConfig>[] = [
		{
			kind: "number",
			name: "bantime",
			label: "Seconds a ban lasts",
			required: true,
			help: "-1 until the ban is lifted by hand; otherwise from 60 to 31536000.",
		},
		{ kind: "number", name: "findtime", label: "Seconds the failures are counted in", required: true, min: 60, max: 86_400 },
		{ kind: "number", name: "maxretry", label: "Failures before a ban", required: true, min: 1, max: 100 },
		{
			kind: "list",
			name: "ignoreip",
			label: "Addresses and networks never banned",
			placeholder: "203.0.113.7\n198.51.100.0/24",
			help: "One address or network a line.",
		},
	];
	function writeFail2ban(values: Fail2banConfig): Promise<Fail2banResource> {
		return serverSecurityApi.configureFail2ban(serverId, values).then(() => ({ id: serverId, config: values }));
	}

	const setFail2banMut = useMutation(
		(enabled: boolean) => serverSecurityApi.setFail2banEnabled(serverId, enabled),
		{ onSuccess: () => void fail2ban.refetch() },
	);

	type BanValues = { ip: string };
	let banValues = $state<BanValues>({ ip: "" });
	const banFields: Field<BanValues>[] = [
		{
			kind: "text",
			name: "ip",
			label: "Address to ban",
			required: true,
			placeholder: "203.0.113.7",
			help: "On every port, until it is unbanned by hand.",
		},
	];
	const banMut = useMutation((values: BanValues) => serverSecurityApi.ban(serverId, values.ip.trim()), {
		onSuccess: () => {
			banValues = { ip: "" };
			void fail2ban.refetch();
		},
	});
	const unbanMut = useMutation(
		(ban: Fail2banBan) => serverSecurityApi.unban(serverId, ban.jail, ban.ip),
		{ onSuccess: () => void fail2ban.refetch() },
	);

	type JailRow = Fail2banJail & { id: string };
	const jailRows = $derived<JailRow[] | null>(fail2ban.data?.jails.map((jail) => ({ ...jail, id: jail.name })) ?? null);
	const jailColumns: Column<JailRow>[] = [
		{ label: "Jail", value: (row) => row.name },
		{ label: "Failed now", value: (row) => row.currently_failed },
		{ label: "Banned now", value: (row) => row.currently_banned },
		{ label: "Banned in total", value: (row) => row.total_banned },
	];

	type BanRow = Fail2banBan & { id: string };
	const banRows = $derived<BanRow[] | null>(
		fail2ban.data?.bans.map((ban) => ({ ...ban, id: `${ban.jail}|${ban.ip}|${ban.banned_at ?? ""}` })) ?? null,
	);
	const banColumns: Column<BanRow>[] = [
		{ label: "Address", value: (row) => row.ip, class: "font-mono text-xs" },
		{ label: "Jail", value: (row) => row.jail },
		{ label: "Banned at", value: (row) => row.banned_at },
		{ label: "Ends", value: (row) => (row.permanent ? "Not until it is unbanned" : row.expires_at) },
	];

	// ── The ports exposed to the network ─────────────────────────────────

	const ports = useQuery(() => serverSecurityApi.exposedPorts(serverId));
	type PortRow = ExposedPort & { id: string };
	const portRows = $derived<PortRow[] | null>(
		ports.data?.ports.map((port) => ({ ...port, id: `${port.protocol}/${port.port}/${port.docker_name ?? port.process ?? ""}` })) ?? null,
	);
	const portColumns: Column<PortRow>[] = [
		{ label: "Port", value: (row) => `${row.protocol}/${row.port}`, class: "font-mono text-xs" },
		{ label: "Listens on", value: (row) => row.addresses.join(", ") },
		{ label: "Process", value: (row) => row.process },
		{ label: "Container", value: (row) => row.docker_name },
		{ label: "Service", value: (row) => row.label },
		{ label: "Risk", value: (row) => row.risk.charAt(0).toUpperCase() + row.risk.slice(1) },
	];

	// ── SSH ──────────────────────────────────────────────────────────────

	const ssh = useQuery(() => serverSecurityApi.ssh(serverId));
	type SshValues = { passwordAuthentication: boolean; permitRootLogin: SshSettings["permit_root_login"]; maxAuthTries: number };
	type SshResource = { id: string; settings: SshSettings };
	const sshFields: Field<SshValues>[] = [
		{ kind: "toggle", name: "passwordAuthentication", label: "Allow logging in with a password" },
		{
			kind: "select",
			name: "permitRootLogin",
			label: "root may log in",
			options: [
				{ value: "yes", label: "With a password or a key" },
				{ value: "prohibit-password", label: "With a key only" },
				{ value: "no", label: "Never" },
			],
		},
		{ kind: "number", name: "maxAuthTries", label: "Attempts one connection allows", required: true, min: 1, max: 10 },
	];
	const sshResource = $derived<SshResource | null>(ssh.data ? { id: serverId, settings: ssh.data.settings } : null);
	function readSsh(resource: SshResource): SshValues {
		return {
			passwordAuthentication: resource.settings.password_authentication,
			permitRootLogin: resource.settings.permit_root_login,
			maxAuthTries: resource.settings.max_auth_tries,
		};
	}
	function writeSsh(values: SshValues): Promise<SshResource> {
		const settings: SshSettings = {
			password_authentication: values.passwordAuthentication,
			permit_root_login: values.permitRootLogin,
			max_auth_tries: values.maxAuthTries,
		};
		return serverSecurityApi.updateSshSettings(serverId, settings).then(() => ({ id: serverId, settings }));
	}

	type KeyRow = AuthorizedKey & { id: string };
	const keyRows = $derived<KeyRow[] | null>(ssh.data?.authorized_keys.map((key) => ({ ...key, id: key.fingerprint })) ?? null);
	const keyColumns: Column<KeyRow>[] = [
		{ label: "Type", value: (row) => row.key_type },
		{ label: "Bits", value: (row) => row.bits },
		{ label: "Comment", value: (row) => row.comment },
		{ label: "Fingerprint", value: (row) => row.fingerprint, class: "font-mono text-xs" },
	];

	// ── The sessions and the logins ──────────────────────────────────────

	const activity = useQuery(() => serverSecurityApi.activity(serverId));
	let leaving = $state<ActiveSession | null>(null);
	let banLeaving = $state(false);
	const disconnectMut = useMutation(
		(session: ActiveSession) => serverSecurityApi.disconnectSession(serverId, session.terminal, banLeaving ? session.from ?? null : null),
		{
			onSuccess: () => {
				leaving = null;
				void activity.refetch();
				void fail2ban.refetch();
			},
		},
	);
	// A ban from the list of the addresses that failed to log in.
	const banAddressMut = useMutation((ip: string) => serverSecurityApi.ban(serverId, ip), {
		onSuccess: () => void fail2ban.refetch(),
	});

	type SessionRow = ActiveSession & { id: string };
	type LoginRow = { id: string; user: string; terminal: string; from: string; when: string };
	type FailedRow = { id: string; ip: string; attempts: number };
	const sessionRows = $derived<SessionRow[] | null>(
		activity.data?.active_sessions.map((session) => ({ ...session, id: `${session.user}:${session.terminal}` })) ?? null,
	);
	const sessionColumns: Column<SessionRow>[] = [
		{ label: "User", value: (row) => row.user },
		{ label: "Terminal", value: (row) => row.terminal },
		{ label: "Since", value: (row) => row.since },
		{ label: "From", value: (row) => row.from },
	];
	const loginRows = $derived<LoginRow[] | null>(
		activity.data?.recent_logins.map((login, index) => ({ ...login, id: `${index}:${login.user}:${login.when}` })) ?? null,
	);
	const loginColumns: Column<LoginRow>[] = [
		{ label: "User", value: (row) => row.user },
		{ label: "Terminal", value: (row) => row.terminal },
		{ label: "From", value: (row) => row.from },
		{ label: "When", value: (row) => row.when },
	];
	const failedRows = $derived<FailedRow[] | null>(
		activity.data?.failed_logins.map((source) => ({ ...source, id: source.ip })) ?? null,
	);
	const failedColumns: Column<FailedRow>[] = [
		{ label: "Address", value: (row) => row.ip, class: "font-mono text-xs" },
		{ label: "Failures", value: (row) => row.attempts },
	];

	// ── The terminal ─────────────────────────────────────────────────────

	const terminal = useQuery(() => serverSecurityApi.terminalControls(serverId));
	type TerminalValues = { enabled: boolean; allowedIps: string[] };
	type TerminalResource = { id: string; controls: Schema<"TerminalControls"> };
	const terminalFields: Field<TerminalValues>[] = [
		{ kind: "toggle", name: "enabled", label: "Open a shell on this server from the panel" },
		{
			kind: "list",
			name: "allowedIps",
			label: "Addresses a terminal may connect from",
			placeholder: "203.0.113.7\n198.51.100.0/24",
			help: "One address or network a line; empty lets every address in.",
		},
	];
	const terminalResource = $derived<TerminalResource | null>(terminal.data ? { id: serverId, controls: terminal.data } : null);
	function writeTerminal(values: TerminalValues): Promise<TerminalResource> {
		return serverSecurityApi
			.updateTerminalControls(serverId, { enabled: values.enabled, allowedIps: values.allowedIps })
			.then((controls) => ({ id: serverId, controls }));
	}

	// ── Patching ─────────────────────────────────────────────────────────

	// The updates are read on request: the check refreshes the lists of packages on the server.
	let updates = $state<PendingUpdates | null>(null);
	const checkMut = useMutation((_v: void) => serverSecurityApi.updates(serverId), {
		onSuccess: (found) => {
			updates = found;
		},
	});
	// One job at a time updates the packages or reboots the server; its log streams while it runs.
	let patchJob = $state<{ id: string; title: string } | null>(null);
	const updateOneMut = useMutation((packageName: string) => serverSecurityApi.updatePackage(serverId, packageName), {
		onSuccess: (job, packageName) => {
			patchJob = { id: job.job_id, title: `Updating ${packageName}` };
		},
	});
	const updateAllMut = useMutation((_v: void) => serverSecurityApi.updateAllPackages(serverId), {
		onSuccess: (job) => {
			armed = null;
			patchJob = { id: job.job_id, title: "Updating every package" };
		},
	});
	const rebootMut = useMutation((_v: void) => serverSecurityApi.reboot(serverId), {
		onSuccess: (job) => {
			armed = null;
			patchJob = { id: job.job_id, title: "Rebooting" };
		},
	});

	type UpdateRow = PendingUpdate & { id: string };
	const updateRows = $derived<UpdateRow[] | null>(updates?.updates.map((update) => ({ ...update, id: update.name })) ?? null);
	const updateColumns: Column<UpdateRow>[] = [
		{ label: "Package", value: (row) => row.name, class: "font-mono text-xs" },
		{ label: "Installed", value: (row) => row.installed },
		{ label: "Goes to", value: (row) => row.candidate },
		{ label: "Security", value: (row) => (row.security === null ? null : row.security ? "Yes" : "No") },
	];

	const automatic = useQuery(() => serverSecurityApi.automaticUpdates(serverId));
	type AutomaticValues = { enabled: boolean; time: string };
	type AutomaticResource = { id: string; settings: AutomaticSecurityUpdates };
	const automaticFields: Field<AutomaticValues>[] = [
		{ kind: "toggle", name: "enabled", label: "Install its security updates on its own" },
		{
			kind: "text",
			name: "time",
			label: "Time of day",
			placeholder: "The distribution's own timer",
			help: "As HH:MM. It counts only while the updates are on.",
		},
	];
	const automaticResource = $derived<AutomaticResource | null>(
		automatic.data ? { id: serverId, settings: automatic.data } : null,
	);
	function readAutomatic(resource: AutomaticResource): AutomaticValues {
		return { enabled: resource.settings.enabled, time: resource.settings.time ?? "" };
	}
	function writeAutomatic(values: AutomaticValues): Promise<AutomaticResource> {
		const time = values.time.trim();
		return serverSecurityApi
			.configureAutomaticUpdates(serverId, { enabled: values.enabled, ...(time ? { time } : {}) })
			.then(() => ({ id: serverId, settings: { supported: true, enabled: values.enabled, time: time || null } }));
	}

	// ── What waits for its text to be typed ──────────────────────────────

	const removeKeyMut = useMutation(
		(key: AuthorizedKey) => serverSecurityApi.removeAuthorizedKey(serverId, key.fingerprint),
		{
			onSuccess: () => {
				armed = null;
				void ssh.refetch();
			},
		},
	);

	let armed = $state<{ kind: "update-all" } | { kind: "reboot" } | { kind: "key"; key: AuthorizedKey } | null>(null);
	const armedView = $derived.by(() => {
		if (!armed) return null;
		if (armed.kind === "update-all") {
			return {
				title: "Update every package?",
				description: `Every package of ${name} that has an update is replaced now, and one that needs it makes the server ask for a reboot.`,
				expected: name,
				label: "Update all",
				busy: updateAllMut.isPending,
				error: updateAllMut.error,
			};
		}
		if (armed.kind === "reboot") {
			return {
				title: `Reboot ${name}?`,
				description: "Every container on the server stops, and the sites it serves are unreachable until it is back. Oxploy waits for SSH and Docker to answer again.",
				expected: name,
				label: "Reboot",
				busy: rebootMut.isPending,
				error: rebootMut.error,
			};
		}
		return {
			title: "Remove the key?",
			description: `The key ${armed.key.key_type} ${armed.key.fingerprint} can no longer log in to ${name}. To allow it again, it has to be added back on the server.`,
			expected: armed.key.fingerprint,
			label: "Remove",
			busy: removeKeyMut.isPending,
			error: removeKeyMut.error,
		};
	});
	function runArmed() {
		if (!armed) return;
		if (armed.kind === "update-all") updateAllMut.mutate();
		else if (armed.kind === "reboot") rebootMut.mutate();
		else removeKeyMut.mutate(armed.key);
	}
</script>

<section class={section} aria-labelledby="server-validation">
	<h2 id="server-validation" class="text-sm font-semibold">Validation</h2>
	<p class="text-sm text-muted-foreground">Each check of the server on its own. A deploy needs SSH and Docker; the rest say what a build or a deploy would lack.</p>
	<div class="flex flex-wrap items-center gap-3">
		<Button variant="outline" size="sm" disabled={validateMut.isPending} onclick={() => validateMut.mutate()}>
			{validateMut.isPending ? "Validating…" : validation ? "Validate again" : "Validate"}
		</Button>
		{#if validation}
			<span class={validation.valid ? "text-sm text-muted-foreground" : alert}>
				{validation.valid ? "A deploy can run on this server." : validation.message}
			</span>
		{/if}
	</div>
	{#if validateMut.error}
		<p role="alert" class={alert}>{validateMut.error}</p>
	{/if}
	<ResourceTable
		columns={checkColumns}
		rows={checkRows}
		loading={validateMut.isPending && !validation}
		emptyText="No check has run on this server from here."
	/>
	<div class="flex flex-wrap items-center gap-3 border-t pt-3">
		<Button
			variant="outline"
			size="sm"
			disabled={auditMut.isPending}
			onclick={() => {
				auditMut.reset();
				auditMut.mutate();
			}}
		>
			{auditMut.isPending ? "Auditing…" : "Run the security audit"}
		</Button>
		<span class="text-sm text-muted-foreground">
			A firewall, the settings of sshd, fail2ban, unattended upgrades, and whether Oxploy logs in as root.
		</span>
	</div>
	{#if auditMut.error}
		<p role="alert" class={alert}>{auditMut.error}</p>
	{:else if audit}
		<ul class="list-disc pl-5 text-sm">
			{#each audit.findings as finding (finding)}
				<li>{finding}</li>
			{/each}
		</ul>
		{#if audit.firewall_detail}
			<pre class="max-h-40 overflow-auto rounded-lg border bg-muted/30 p-3 font-mono text-xs whitespace-pre-wrap">{audit.firewall_detail}</pre>
		{/if}
	{/if}
</section>

{#if cloud}
	<section class={section} aria-labelledby="server-cloud">
		<h2 id="server-cloud" class="text-sm font-semibold">At the cloud provider</h2>
		{#if atProvider.isLoading}
			<p role="status" class="text-sm text-muted-foreground">Loading…</p>
		{:else if atProvider.error}
			<div role="alert" class="flex flex-col items-start gap-2 text-sm">
				<p class="text-destructive">{atProvider.error}</p>
				<Button variant="outline" size="sm" onclick={() => atProvider.refetch()}>Retry</Button>
			</div>
		{:else if atProvider.data}
			<dl class={list}>
				<dt class="text-muted-foreground">Provider</dt>
				<dd>{atProvider.data.provider}</dd>
				<dt class="text-muted-foreground">Ordered as</dt>
				<dd>{atProvider.data.region} · {atProvider.data.size} · {atProvider.data.image}</dd>
				<dt class="text-muted-foreground">Making it Oxploy's</dt>
				<dd>
					{atProvider.data.provision_status}{atProvider.data.provision_error ? `: ${atProvider.data.provision_error}` : ""}
				</dd>
				<dt class="text-muted-foreground">There now</dt>
				<dd>
					{atProvider.data.status}
					{#if atProvider.data.name_at_provider}· named {atProvider.data.name_at_provider}{/if}
					{#if atProvider.data.ipv4}· at {atProvider.data.ipv4}{/if}
					{#if atProvider.data.created_at_provider}· since {atProvider.data.created_at_provider}{/if}
				</dd>
			</dl>
			{#if atProvider.data.check_error}
				<p role="alert" class="text-sm text-amber-600 dark:text-amber-400">{atProvider.data.check_error}</p>
			{/if}
			{#if atProvider.data.provision_status === "failed"}
				<div class="flex flex-col items-start gap-2">
					<Button variant="outline" size="sm" disabled={retryMut.isPending} onclick={() => retryMut.mutate()}>
						{retryMut.isPending ? "Queuing…" : "Provision again"}
					</Button>
					<p class="text-xs text-muted-foreground">The server the provider made is used again: none is ordered.</p>
				</div>
			{/if}
		{/if}
		{#if retryMut.error}
			<p role="alert" class={alert}>{retryMut.error}</p>
		{/if}
		{#if provisionJob}
			{@const jobId = provisionJob}
			{#key jobId}
				<JobLog
					title="Making the server one of Oxploy's"
					read={() => cloudProvidersApi.provisionLog(serverId, jobId)}
					ondone={() => atProvider.refetch()}
				/>
			{/key}
		{/if}
	</section>
{/if}

<section class={section} aria-labelledby="server-fail2ban">
	<h2 id="server-fail2ban" class="text-sm font-semibold">fail2ban</h2>
	<p class="text-sm text-muted-foreground">Bans an address that fails to log in too often.</p>
	{#if fail2ban.isLoading}
		<p role="status" class="text-sm text-muted-foreground">Loading…</p>
	{:else if fail2ban.error}
		<div role="alert" class="flex flex-col items-start gap-2 text-sm">
			<p class="text-destructive">{fail2ban.error}</p>
			<Button variant="outline" size="sm" onclick={() => fail2ban.refetch()}>Retry</Button>
		</div>
	{:else if fail2ban.data}
		{@const status = fail2ban.data}
		<dl class={list}>
			<dt class="text-muted-foreground">fail2ban</dt>
			<dd>
				{#if !fail2ban.data.installed}
					Not installed
				{:else if fail2ban.data.active}
					Running
				{:else}
					Installed, and stopped
				{/if}
			</dd>
			{#if fail2ban.data.message}
				<dt class="text-muted-foreground">Note</dt>
				<dd>{fail2ban.data.message}</dd>
			{/if}
		</dl>
		{#if fail2ban.data.installed}
			<div class="flex flex-col items-start gap-2">
				<Button
					variant="outline"
					size="sm"
					disabled={setFail2banMut.isPending}
					onclick={() => setFail2banMut.mutate(!status.active)}
				>
					{setFail2banMut.isPending ? "Working…" : status.active ? "Stop fail2ban" : "Start fail2ban"}
				</Button>
				{#if setFail2banMut.error}
					<p role="alert" class={alert}>{setFail2banMut.error}</p>
				{/if}
			</div>
		{/if}

		<SettingsForm
			title="Configuration"
			description="Saving installs fail2ban where it is missing, and writes the configuration Oxploy keeps on the server."
			fields={fail2banFields}
			resource={fail2banResource}
			read={(resource) => ({ ...resource.config, ignoreip: [...resource.config.ignoreip] })}
			write={writeFail2ban}
			onSaved={() => void fail2ban.refetch()}
		/>

		<h3 class="text-sm font-medium">Jails</h3>
		<ResourceTable columns={jailColumns} rows={jailRows} emptyText="No jail is running." />
		<h3 class="text-sm font-medium">Banned addresses</h3>
		<ResourceTable columns={banColumns} rows={banRows} emptyText="No address is banned.">
			{#snippet actions(ban)}
				<Button
					variant="ghost"
					size="sm"
					disabled={unbanMut.isPending}
					onclick={() => unbanMut.mutate(ban)}
					aria-label="Unban {ban.ip} from {ban.jail}"
				>
					Unban
				</Button>
			{/snippet}
		</ResourceTable>
		{#if unbanMut.error}
			<p role="alert" class={alert}>{unbanMut.error}</p>
		{/if}

		<h3 class="text-sm font-medium">Ban an address by hand</h3>
		<ResourceForm
			class="max-w-md"
			fields={banFields}
			bind:values={banValues}
			submitLabel="Ban"
			pendingLabel="Banning…"
			pending={banMut.isPending}
			error={banMut.error}
			fieldErrors={banMut.fields}
			onsubmit={() => banMut.mutate(banValues)}
		/>
	{/if}
</section>

<section class={section} aria-labelledby="server-ports">
	<h2 id="server-ports" class="text-sm font-semibold">Ports open to the network</h2>
	<p class="text-sm text-muted-foreground">What listens on this server beyond loopback, the riskiest first.</p>
	<ResourceTable
		columns={portColumns}
		rows={portRows}
		loading={ports.isLoading}
		error={ports.error}
		emptyText="Nothing listens on this server beyond loopback."
		onRetry={() => ports.refetch()}
	/>
	{#if ports.data}
		<p class="text-sm text-muted-foreground">
			{#if !ports.data.ufw.installed}
				ufw is not on this server.
			{:else if ports.data.ufw.active}
				ufw is active; a connection nobody allowed is {ports.data.ufw.default_incoming ?? "refused"}.
			{:else}
				ufw is installed, and stopped.
			{/if}
		</p>
	{/if}
</section>

<section class={section} aria-labelledby="server-ssh">
	<h2 id="server-ssh" class="text-sm font-semibold">SSH</h2>
	<p class="text-sm text-muted-foreground">
		The settings of <code class="font-mono text-xs">sshd</code> as it applies them now, and the keys allowed to log in as the user Oxploy reaches the server with.
	</p>
	{#if ssh.isLoading}
		<p role="status" class="text-sm text-muted-foreground">Loading…</p>
	{:else if ssh.error}
		<div role="alert" class="flex flex-col items-start gap-2 text-sm">
			<p class="text-destructive">{ssh.error}</p>
			<Button variant="outline" size="sm" onclick={() => ssh.refetch()}>Retry</Button>
		</div>
	{:else if ssh.data}
		<SettingsForm
			title="Settings"
			description="A change is kept only where a session opened after it still reaches the server; otherwise the server puts the previous settings back by itself."
			fields={sshFields}
			resource={sshResource}
			read={readSsh}
			write={writeSsh}
			onSaved={() => void ssh.refetch()}
		/>
		<h3 class="text-sm font-medium">Keys allowed to log in as {ssh.data.username}</h3>
		<ResourceTable columns={keyColumns} rows={keyRows} emptyText="No key is allowed to log in.">
			{#snippet actions(key)}
				{#if key.used_by_oxploy}
					<Button variant="ghost" size="sm" disabled>Oxploy's own key</Button>
				{:else}
					<Button
						variant="ghost"
						size="sm"
						class="text-destructive hover:text-destructive"
						onclick={() => {
							removeKeyMut.reset();
							armed = { kind: "key", key };
						}}
						aria-label="Remove the key {key.comment || key.fingerprint}"
					>
						Remove
					</Button>
				{/if}
			{/snippet}
		</ResourceTable>
	{/if}
</section>

<section class={section} aria-labelledby="server-activity">
	<h2 id="server-activity" class="text-sm font-semibold">Sessions and logins</h2>
	{#if activity.isLoading}
		<p role="status" class="text-sm text-muted-foreground">Loading…</p>
	{:else if activity.error}
		<div role="alert" class="flex flex-col items-start gap-2 text-sm">
			<p class="text-destructive">{activity.error}</p>
			<Button variant="outline" size="sm" onclick={() => activity.refetch()}>Retry</Button>
		</div>
	{:else if activity.data}
		<h3 class="text-sm font-medium">Logged in now</h3>
		<ResourceTable columns={sessionColumns} rows={sessionRows} emptyText="Nobody is logged in.">
			{#snippet actions(session)}
				<Button
					variant="outline"
					size="sm"
					onclick={() => {
						banLeaving = false;
						disconnectMut.reset();
						leaving = session;
					}}
					aria-label="Disconnect {session.user} on {session.terminal}"
				>
					Disconnect
				</Button>
			{/snippet}
		</ResourceTable>
		<h3 class="text-sm font-medium">The last logins</h3>
		<ResourceTable columns={loginColumns} rows={loginRows} emptyText="No login is recorded." />
		<h3 class="text-sm font-medium">Addresses that failed to log in</h3>
		<p class="text-xs text-muted-foreground">
			{activity.data.failed_logins_total} failures from {activity.data.failed_logins_unique_ips} addresses, read from {activity.data.failed_logins_window}.
		</p>
		<ResourceTable columns={failedColumns} rows={failedRows} emptyText="No address failed to log in.">
			{#snippet actions(source)}
				<Button
					variant="ghost"
					size="sm"
					disabled={banAddressMut.isPending}
					onclick={() => banAddressMut.mutate(source.ip)}
					aria-label="Ban {source.ip}"
				>
					Ban
				</Button>
			{/snippet}
		</ResourceTable>
		{#if banAddressMut.error}
			<p role="alert" class={alert}>{banAddressMut.error}</p>
		{/if}
	{/if}
</section>

<section class={section} aria-labelledby="server-terminal">
	<h2 id="server-terminal" class="text-sm font-semibold">Terminal</h2>
	<p class="text-sm text-muted-foreground">Whether a terminal of the panel may open a shell on this server, and from which addresses.</p>
	{#if terminal.isLoading}
		<p role="status" class="text-sm text-muted-foreground">Loading…</p>
	{:else if terminal.error}
		<div role="alert" class="flex flex-col items-start gap-2 text-sm">
			<p class="text-destructive">{terminal.error}</p>
			<Button variant="outline" size="sm" onclick={() => terminal.refetch()}>Retry</Button>
		</div>
	{:else if terminal.data}
		<SettingsForm
			fields={terminalFields}
			resource={terminalResource}
			read={(resource) => ({ enabled: resource.controls.enabled, allowedIps: [...resource.controls.allowed_ips] })}
			write={writeTerminal}
			onSaved={() => void terminal.refetch()}
		/>
	{/if}
</section>

<section class={section} aria-labelledby="server-patching">
	<h2 id="server-patching" class="text-sm font-semibold">Updates</h2>
	<p class="text-sm text-muted-foreground">
		The updates waiting on the server, from the package manager of its distribution. The check refreshes its lists of packages first, so it takes a moment.
	</p>
	<div class="flex flex-wrap items-center gap-2">
		<Button variant="outline" size="sm" disabled={checkMut.isPending} onclick={() => checkMut.mutate()}>
			{checkMut.isPending ? "Checking…" : updates ? "Check again" : "Check for updates"}
		</Button>
		{#if updates && !patchJob}
			<Button
				variant="outline"
				size="sm"
				disabled={updates.total_updates === 0 || updateAllMut.isPending}
				onclick={() => {
					updateAllMut.reset();
					armed = { kind: "update-all" };
				}}
			>
				Update all
			</Button>
		{/if}
		{#if !local}
			<Button
				variant="outline"
				size="sm"
				class="text-destructive hover:text-destructive"
				disabled={rebootMut.isPending}
				onclick={() => {
					rebootMut.reset();
					armed = { kind: "reboot" };
				}}
			>
				Reboot
			</Button>
		{/if}
	</div>
	{#if checkMut.error}
		<p role="alert" class={alert}>{checkMut.error}</p>
	{:else if updates}
		{#if !updates.supported}
			<p role="alert" class={alert}>
				{updates.os_id || "This server"} has no package manager Oxploy reads, so its updates cannot be listed.
			</p>
		{:else if !updates.check_succeeded}
			<p role="alert" class={alert}>The lists of packages could not be read: {updates.error}</p>
		{:else}
			<p class="text-sm text-muted-foreground">
				{updates.total_updates} package{updates.total_updates === 1 ? "" : "s"} with an update through {updates.package_manager},
				{updates.pending_security_updates.length} of them from a security repository.
				{#if updates.reboot_required}
					The server asks for a reboot to finish: {updates.reboot_required_by.join(", ")}.
				{/if}
				{#if updates.held.length > 0}
					Held back: {updates.held.join(", ")}.
				{/if}
			</p>
			{#if updates.package_manager === "pacman"}
				<p class="text-xs text-muted-foreground">Arch supports no partial upgrade: one package is updated together with every other.</p>
			{/if}
		{/if}
		<ResourceTable columns={updateColumns} rows={updateRows} emptyText="Every package is up to date.">
			{#snippet actions(update)}
				<Button
					variant="ghost"
					size="sm"
					disabled={updateOneMut.isPending}
					onclick={() => updateOneMut.mutate(update.name)}
					aria-label="Update {update.name}"
				>
					Update
				</Button>
			{/snippet}
		</ResourceTable>
	{/if}
	{#if updateOneMut.error}
		<p role="alert" class={alert}>{updateOneMut.error}</p>
	{/if}

	{#if patchJob}
		{@const job = patchJob}
		{#key job.id}
			<JobLog title={job.title} read={() => serverSecurityApi.jobLog(serverId, job.id)} ondone={() => checkMut.mutate()} />
		{/key}
	{/if}

	{#if automatic.error}
		<p role="alert" class={alert}>{automatic.error}</p>
	{:else if automatic.data}
		{#if automatic.data.supported}
			<SettingsForm
				title="Automatic security updates"
				fields={automaticFields}
				resource={automaticResource}
				read={readAutomatic}
				write={writeAutomatic}
				onSaved={() => void automatic.refetch()}
			/>
		{:else}
			<p class="text-sm text-muted-foreground">This server cannot be set to install its security updates on its own.</p>
		{/if}
	{/if}
</section>

{#if !local}
	<section class={section} aria-labelledby="server-agent">
		<h2 id="server-agent" class="text-sm font-semibold">Metrics agent</h2>
		<ServerAgent {serverId} />
	</section>
{/if}

<section class={section} aria-labelledby="server-traffic">
	<h2 id="server-traffic" class="text-sm font-semibold">Traffic analytics</h2>
	<ServerTraffic {serverId} />
</section>

<TypedConfirm
	open={armed !== null}
	title={armedView?.title ?? ""}
	description={armedView?.description ?? ""}
	expected={armedView?.expected ?? ""}
	confirmLabel={armedView?.label ?? "Confirm"}
	pending={armedView?.busy ?? false}
	error={armedView?.error ?? null}
	onconfirm={runArmed}
	onopenchange={(open) => {
		if (!open) armed = null;
	}}
/>

<Dialog open={leaving !== null} onOpenChange={(open) => { if (!open) leaving = null; }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Disconnect {leaving?.user} on {leaving?.terminal}?</DialogTitle>
			<DialogDescription>
				The session is ended on {name}. Its user can log in again.
				{#if leaving?.from}
					To keep its address out, ban it first.
				{/if}
			</DialogDescription>
		</DialogHeader>
		{#if leaving?.from}
			<Label class="font-normal" for="disconnect-ban">
				<input id="disconnect-ban" type="checkbox" class="accent-primary" bind:checked={banLeaving} />
				Ban {leaving.from} before the session ends
			</Label>
		{/if}
		{#if disconnectMut.error}
			<p role="alert" class={alert}>{disconnectMut.error}</p>
		{/if}
		<DialogFooter>
			<Button variant="outline" disabled={disconnectMut.isPending} onclick={() => (leaving = null)}>Cancel</Button>
			<Button variant="destructive" disabled={disconnectMut.isPending} onclick={() => leaving && disconnectMut.mutate(leaving)}>
				{disconnectMut.isPending ? "Disconnecting…" : "Disconnect"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
