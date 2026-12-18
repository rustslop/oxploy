<script lang="ts">
	import { untrack } from "svelte";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import {
		applicationsApi,
		certificatesApi,
		composeApi,
		dnsProvidersApi,
		serverProxyApi,
		serverSettingsApi,
		type AcmeCertificate,
		type AcmeSnapshot,
		type DiscoveredRouter,
		type AcmeCertificates,
		type CloudflareTunnel,
		type ForwardAuthStatus,
		type ProxySwitch,
		type ProxyType,
	} from "$lib/api/client";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import SettingsForm from "$lib/components/shared/SettingsForm.svelte";
	import TypedConfirm from "$lib/components/shared/TypedConfirm.svelte";
	import { Button } from "$lib/components/ui/button";
	import {
		Dialog,
		DialogClose,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
	} from "$lib/components/ui/dialog";

	// The proxy of one server, the certificates it holds, its Cloudflare Tunnel and its auth service.
	// The page mounts it again for each server, so nothing read for another server is shown here.
	let { serverId, local }: { serverId: string; local: boolean } = $props();

	const PROXY_LABELS: Record<ProxyType, string> = {
		traefik: "Traefik",
		caddy: "Caddy",
		none: "no proxy of ours",
	};
	const CERTIFICATE_TYPES = [
		{ value: "letsencrypt", label: "Let's Encrypt" },
		{ value: "none", label: "None" },
		{ value: "custom", label: "An uploaded certificate, or a named resolver" },
	];
	const section = "flex flex-col gap-3 rounded-lg border p-4";
	const verdict = (ok: boolean) => `text-sm ${ok ? "text-muted-foreground" : "text-destructive"}`;

	// ── The proxy ────────────────────────────────────────────────────────

	const proxy = useQuery(() => serverProxyApi.get(serverId));

	type ProxyChoice = { proxy_type: ProxyType };
	let choice = $state<ProxyChoice>({ proxy_type: "traefik" });
	// The choice follows the proxy the server is read to route through.
	$effect(() => {
		if (proxy.data) choice.proxy_type = proxy.data.proxy_type;
	});
	const choiceFields: Field<ProxyChoice>[] = [
		{
			kind: "select",
			name: "proxy_type",
			label: "Proxy",
			options: [
				{ value: "traefik", label: "Traefik" },
				{ value: "caddy", label: "Caddy" },
				{ value: "none", label: "None: this server runs its own proxy" },
			],
		},
	];

	let confirmSwitch = $state(false);
	let switched = $state<ProxySwitch | null>(null);
	const switchMut = useMutation(
		(type: ProxyType) => serverProxyApi.switch(serverId, { proxy_type: type, confirm: true }),
		{
			onSuccess: (result) => {
				switched = result;
				confirmSwitch = false;
				void proxy.refetch();
			},
		},
	);
	const unrouted = $derived.by(() => {
		if (!switched) return [];
		const services = [
			...switched.applications.map((entry) => ({ name: entry.app_name, error: entry.error })),
			...switched.previews.map((entry) => ({ name: `${entry.app_name} (preview)`, error: entry.error })),
			...(switched.forward_auth
				? [{ name: `the auth service at ${switched.forward_auth.auth_domain}`, error: switched.forward_auth.error }]
				: []),
			...(switched.panel ? [{ name: "the panel", error: switched.panel.error }] : []),
		];
		return services.filter((entry) => entry.error !== null);
	});

	// ── The certificates Let's Encrypt issued ───────────────────────────

	// Only a server that routes through Traefik holds them, so none is asked for before the proxy
	// is read, and none is asked of a server that routes through another proxy.
	const acme = useQuery((): Promise<AcmeCertificates | null> =>
		proxy.data?.proxy_type === "traefik" ? serverProxyApi.acmeCertificates(serverId) : Promise.resolve(null),
	);
	// untrack (P17.S21): refetch reads the query's own state before its first
	// await, so untracked it cannot make this effect run again on its answer.
	$effect(() => {
		if (proxy.data?.proxy_type === "traefik") untrack(() => void acme.refetch());
	});

	function expiry(certificate: AcmeCertificate): string | null {
		const days = certificate.expires_in_days;
		if (days === null || days === undefined) return certificate.expires_at ?? null;
		if (days < 0) return `expired ${-days} days ago`;
		return days === 0 ? "today" : `in ${days} days`;
	}

	const certificateColumns: Column<AcmeCertificate>[] = [
		{ label: "Domain", value: (row) => row.main_domain, class: "font-mono text-xs" },
		{ label: "Also covers", value: (row) => row.sans.filter((san) => san !== row.main_domain).join(", ") },
		{ label: "Issuer", value: (row) => row.issuer },
		{ label: "Expires", value: expiry },
		{
			label: "In use",
			value: (row) => (row.in_use === null || row.in_use === undefined ? null : row.in_use ? "Yes" : "No"),
		},
	];

	let deletingCertificate = $state<AcmeCertificate | null>(null);
	const deleteCertificateMut = useMutation(
		(certificate: AcmeCertificate) => serverProxyApi.deleteAcmeCertificate(serverId, certificate.id),
		{
			onSuccess: () => {
				deletingCertificate = null;
				void acme.refetch();
			},
		},
	);

	// ── Rebuild, checks (PRX-020, DOM-012) ──────────────────────────────

	let reconcileNote = $state<string | null>(null);
	const reconcileMut = useMutation(
		() => serverProxyApi.reconcile(serverId),
		{
			onSuccess: (result) => {
				reconcileNote = `Writing every route again is queued (job ${result.job_id}).`;
			},
		},
	);

	let expiryReport = $state<{ checked: number; expiring: number; alerted: number } | null>(null);
	const expiryMut = useMutation(() => serverProxyApi.checkCertificateExpiry(), { onSuccess: (r) => (expiryReport = r) });
	let proxyVersionReport = $state<{ checked: number; outdated: number } | null>(null);
	const proxyVersionMut = useMutation(() => serverSettingsApi.checkProxyVersions(), { onSuccess: (r) => (proxyVersionReport = r) });

	// ── The wildcard domain (DOM-013) ───────────────────────────────────

	const wildcard = useQuery(() => serverProxyApi.wildcardDomain(serverId));
	type WildcardValues = { wildcard_domain: string };
	let wildcardValues = $state<WildcardValues>({ wildcard_domain: "" });
	let wildcardPrimed = $state(false);
	$effect(() => {
		if (wildcard.data && !wildcardPrimed) {
			wildcardPrimed = true;
			wildcardValues = { wildcard_domain: wildcard.data.wildcard_domain ?? "" };
		}
	});
	const wildcardFields: Field<WildcardValues>[] = [
		{
			kind: "text",
			name: "wildcard_domain",
			label: "Wildcard domain",
			placeholder: "example.com",
			help: "Every default URL of this server is a subdomain of it. Empty goes back to the default. Only URLs made from now on use it.",
		},
	];
	const saveWildcardMut = useMutation(
		(v: WildcardValues) => serverProxyApi.setWildcardDomain(serverId, v.wildcard_domain.trim() || null),
		{
			onSuccess: () => void wildcard.refetch(),
		},
	);

	// ── Snapshots of acme.json (DOM-011) ─────────────────────────────────

	const snapshots = useQuery((): Promise<AcmeSnapshot[] | null> =>
		proxy.data?.proxy_type === "traefik" ? serverProxyApi.acmeSnapshots(serverId) : Promise.resolve(null),
	);
	$effect(() => {
		if (proxy.data?.proxy_type === "traefik") untrack(() => void snapshots.refetch());
	});
	const snapshotColumns: Column<AcmeSnapshot & { id: string }>[] = [
		{ label: "Snapshot", value: (row) => row.name, class: "font-mono text-xs" },
		{ label: "Made at", value: (row) => row.created_at },
		{ label: "Size", value: (row) => `${row.size_bytes} bytes` },
	];
	const createSnapshotMut = useMutation(() => serverProxyApi.createAcmeSnapshot(serverId), {
		onSuccess: () => void snapshots.refetch(),
	});
	let snapshotToRestore = $state<string | null>(null);
	const restoreSnapshotMut = useMutation((name: string) => serverProxyApi.restoreAcmeSnapshot(serverId, name), {
		onSuccess: () => {
			snapshotToRestore = null;
			void snapshots.refetch();
			void acme.refetch();
		},
	});
	let snapshotToDelete = $state<string | null>(null);
	const deleteSnapshotMut = useMutation((name: string) => serverProxyApi.deleteAcmeSnapshot(serverId, name), {
		onSuccess: () => {
			snapshotToDelete = null;
			void snapshots.refetch();
		},
	});

	// ── Routers of an existing Traefik (PRX-021) ─────────────────────────

	let discovered = $state<DiscoveredRouter[] | null>(null);
	const readDiscoveryMut = useMutation(
		() => serverProxyApi.discovery(serverId),
		{
			onSuccess: (result) => {
				discovered = result.routers;
				chosenRouters = new Set(result.routers.filter((router) => router.importable).map((router) => router.name));
			},
		},
	);
	let chosenRouters = $state<Set<string>>(new Set());
	function toggleRouter(name: string) {
		const next = new Set(chosenRouters);
		if (next.has(name)) next.delete(name);
		else next.add(name);
		chosenRouters = next;
	}
	const routerColumns: Column<DiscoveredRouter & { id: string }>[] = [
		{ label: "Router", value: (row) => row.name, class: "font-mono text-xs" },
		{ label: "Hosts", value: (row) => row.hosts.join(", ") },
		{ label: "HTTPS", value: (row) => (row.https ? "Yes" : "No") },
		{ label: "Importable", value: (row) => (row.importable ? "Yes" : (row.reason ?? "No")) },
	];
	const ownerApps = useQuery(() => applicationsApi.list());
	const ownerComposes = useQuery(() => composeApi.list());
	const appOwners = $derived(
		(ownerApps.data ?? []).filter((app) => (serverId === "local" ? !app.server_id : app.server_id === serverId)),
	);
	const composeOwners = $derived(
		(ownerComposes.data ?? []).filter((compose) => (serverId === "local" ? !compose.server_id : compose.server_id === serverId)),
	);
	type ImportValues = { owner: string };
	let importValues = $state<ImportValues>({ owner: "" });
	const importFields = $derived<Field<ImportValues>[]>([
		{
			kind: "select",
			name: "owner",
			label: "Domains belong to",
			required: true,
			options: [
				...appOwners.map((app) => ({ value: `app:${app.id}`, label: `Application ${app.name}` })),
				...composeOwners.map((compose) => ({ value: `compose:${compose.id}`, label: `Compose ${compose.name}` })),
			],
			help: "Each chosen router becomes a domain of this application or compose.",
		},
	]);
	let importNote = $state<string | null>(null);
	const importRoutersMut = useMutation(
		(v: ImportValues) => {
			const [kind, ownerId] = v.owner.split(":");
			return serverProxyApi.importRouters(serverId, {
				...(kind === "app" ? { application_id: ownerId } : { compose_id: ownerId }),
				confirm: true,
				routers: [...chosenRouters].map((name) => ({ name })),
			});
		},
		{
			onSuccess: (result) => {
				importNote = `Imported ${result.imported.length} router(s); skipped ${result.skipped.length}. ${result.note}`;
				void readDiscoveryMut.mutate();
			},
		},
	);

	// ── The Cloudflare Tunnel ───────────────────────────────────────────

	const tunnel = useQuery((): Promise<CloudflareTunnel | null> =>
		local ? Promise.resolve(null) : serverProxyApi.tunnel(serverId),
	);
	const dnsProviders = useQuery(() => dnsProvidersApi.list());
	const cloudflareProviders = $derived(
		(dnsProviders.data ?? []).filter((provider) => provider.provider_type === "cloudflare"),
	);

	type TunnelValues = { how: "token" | "make"; token: string; dns_provider_id: string; ssh_hostname: string };
	const emptyTunnel: TunnelValues = { how: "token", token: "", dns_provider_id: "", ssh_hostname: "" };
	let tunnelValues = $state<TunnelValues>({ ...emptyTunnel });
	const tunnelFields = $derived.by(() => {
		const fields: Field<TunnelValues>[] = [
			{
				kind: "select",
				name: "how",
				label: "The tunnel",
				options: [
					{ value: "token", label: "One configured at Cloudflare by hand, by its token" },
					{ value: "make", label: "One Oxploy makes at Cloudflare, through a DNS provider" },
				],
			},
		];
		if (tunnelValues.how === "token") {
			fields.push({ kind: "secret", name: "token", label: "Token", required: true });
		} else {
			fields.push({
				kind: "select",
				name: "dns_provider_id",
				label: "Cloudflare DNS provider",
				required: true,
				placeholder: "Choose a provider",
				options: cloudflareProviders.map((provider) => ({ value: provider.id, label: provider.name })),
			});
		}
		fields.push({
			kind: "text",
			name: "ssh_hostname",
			label: "Hostname that carries the SSH of this server",
			required: tunnelValues.how === "make",
			help: "Such as ssh.example.com. Given, SSH to the server goes through the tunnel from the next connection on.",
		});
		return fields;
	});

	// What the last request to the tunnel did, and what did not go as asked.
	let tunnelNote = $state<{ ok: boolean; text: string } | null>(null);
	function said(answer: { message?: string | null; warning?: string | null }) {
		const warning = answer.warning ?? null;
		tunnelNote = { ok: warning === null, text: [answer.message, warning].filter(Boolean).join(" ") };
	}

	const enableTunnelMut = useMutation(
		(_v: void) =>
			serverProxyApi.enableTunnel(serverId, {
				...(tunnelValues.how === "token"
					? { token: tunnelValues.token.trim() }
					: { dns_provider_id: tunnelValues.dns_provider_id }),
				...(tunnelValues.ssh_hostname.trim() ? { ssh_hostname: tunnelValues.ssh_hostname.trim() } : {}),
			}),
		{
			onSuccess: (answer) => {
				said(answer);
				tunnelValues = { ...emptyTunnel };
				void tunnel.refetch();
			},
		},
	);
	const updateTunnelMut = useMutation(
		(_v: void) => serverProxyApi.updateTunnel(serverId),
		{
			onSuccess: (answer) => {
				said(answer);
				void tunnel.refetch();
			},
		},
	);
	let confirmDisableTunnel = $state(false);
	const disableTunnelMut = useMutation(
		(_v: void) => serverProxyApi.disableTunnel(serverId),
		{
			onSuccess: (answer) => {
				said(answer);
				confirmDisableTunnel = false;
				void tunnel.refetch();
			},
		},
	);

	// ── Forward auth ────────────────────────────────────────────────────

	const forwardAuth = useQuery(() => serverProxyApi.forwardAuth(serverId));
	const ssoProviders = useQuery(() => serverProxyApi.forwardAuthProviders());
	const certificates = useQuery(() => certificatesApi.list());

	type AuthValues = {
		auth_domain: string;
		base_domain: string;
		provider_id: string;
		https: boolean;
		certificate_type: string;
		certificate_id: string;
		custom_cert_resolver: string;
	};
	const authFields = $derived<Field<AuthValues>[]>([
		{ kind: "text", name: "auth_domain", label: "Auth domain", required: true, placeholder: "auth.example.com" },
		{
			kind: "text",
			name: "base_domain",
			label: "Base domain",
			required: true,
			placeholder: "example.com",
			help: "A sign-in is valid for every host under it, and the auth domain has to be one of them.",
		},
		{
			kind: "select",
			name: "provider_id",
			label: "Sign-in provider",
			required: true,
			placeholder: "Choose an SSO provider",
			options: (ssoProviders.data ?? []).map((provider) => ({ value: provider.provider_id, label: provider.provider_id })),
			help: "An SSO provider with an OpenID Connect configuration; one without is refused.",
		},
		{ kind: "toggle", name: "https", label: "Serve the auth domain over HTTPS" },
		{ kind: "select", name: "certificate_type", label: "Certificate", options: CERTIFICATE_TYPES },
		{
			kind: "select",
			name: "certificate_id",
			label: "Uploaded certificate",
			placeholder: "None",
			options: (certificates.data ?? []).map((certificate) => ({ value: certificate.id, label: certificate.name })),
		},
		{ kind: "text", name: "custom_cert_resolver", label: "Name of an ACME resolver" },
	]);

	type AuthResource = { id: string; status: ForwardAuthStatus };
	function readAuth(resource: AuthResource): AuthValues {
		const { status } = resource;
		return {
			auth_domain: status.auth_domain ?? "",
			base_domain: status.base_domain ?? "",
			provider_id: status.provider_id ?? "",
			https: status.https,
			certificate_type: status.certificate_type ?? "letsencrypt",
			certificate_id: status.certificate_id ?? "",
			custom_cert_resolver: status.custom_cert_resolver ?? "",
		};
	}
	function writeAuth(values: AuthValues): Promise<AuthResource> {
		return serverProxyApi
			.deployForwardAuth(serverId, {
				auth_domain: values.auth_domain.trim(),
				base_domain: values.base_domain.trim(),
				provider_id: values.provider_id,
				https: values.https,
				certificate_type: values.certificate_type,
				...(values.certificate_id ? { certificate_id: values.certificate_id } : {}),
				...(values.custom_cert_resolver.trim() ? { custom_cert_resolver: values.custom_cert_resolver.trim() } : {}),
			})
			.then((status) => ({ id: serverId, status }));
	}
	const authResource = $derived<AuthResource | null>(
		forwardAuth.data ? { id: serverId, status: forwardAuth.data } : null,
	);
	const protectedColumns: Column<AuthResource["status"]["protected_domains"][number] & { id: string }>[] = [
		{ label: "Protected domain", value: (row) => row.host, class: "font-mono text-xs" },
	];
	// The answer of the last deploy, which alone says how the DNS of the auth domain stands.
	let deployed = $state<ForwardAuthStatus | null>(null);
	let confirmRemoveAuth = $state(false);
	const removeAuthMut = useMutation(
		(_v: void) => serverProxyApi.removeForwardAuth(serverId),
		{
			onSuccess: () => {
				confirmRemoveAuth = false;
				void forwardAuth.refetch();
			},
		},
	);
</script>

<section class={section} aria-labelledby="proxy-of-server">
	<h2 id="proxy-of-server" class="text-sm font-semibold">Proxy</h2>
	{#if proxy.isLoading}
		<p role="status" class="text-sm text-muted-foreground">Loading…</p>
	{:else if proxy.error}
		<div role="alert" class="flex flex-col items-start gap-2 text-sm">
			<p class="text-destructive">{proxy.error}</p>
			<Button variant="outline" size="sm" onclick={() => proxy.refetch()}>Retry</Button>
		</div>
	{:else if proxy.data}
		<p class="text-sm">
			This server routes through <span class="font-medium">{PROXY_LABELS[proxy.data.proxy_type]}</span>.
		</p>
		{#if proxy.data.warning}
			<p role="alert" class="text-sm text-amber-600 dark:text-amber-400">{proxy.data.warning}</p>
		{/if}
		{#if proxy.data.unsupported.length > 0}
			<p class="text-sm text-muted-foreground">
				This proxy cannot honour: {proxy.data.unsupported.map((feature) => feature.replaceAll("_", " ")).join(", ")}.
			</p>
		{/if}
		<ResourceForm
			class="max-w-md"
			fields={choiceFields}
			bind:values={choice}
			submitLabel="Switch"
			pendingLabel="Switching…"
			disabled={choice.proxy_type === proxy.data.proxy_type}
			error={switchMut.error}
			fieldErrors={switchMut.fields}
			onsubmit={() => (confirmSwitch = true)}
		/>
	{/if}

	{#if switched}
		<div role="status" class="flex flex-col gap-1 text-sm">
			{#if switched.changed}
				<p class={verdict(switched.note === null)}>
					Switched from {PROXY_LABELS[switched.previous]} to {PROXY_LABELS[switched.proxy_type]}.
					{switched.proxy_container_replaced === false ? " The proxy container was not replaced." : ""}
				</p>
			{:else}
				<p class="text-muted-foreground">The server already routed through {PROXY_LABELS[switched.proxy_type]}; nothing was done.</p>
			{/if}
			{#if switched.note}
				<p role="alert" class="text-destructive">{switched.note}</p>
			{/if}
			{#if unrouted.length > 0}
				<ul class="list-disc pl-5 text-destructive">
					{#each unrouted as entry (entry.name)}
						<li>The routes of {entry.name} were not written: {entry.error}</li>
					{/each}
				</ul>
			{/if}
		</div>
	{/if}
	<div class="flex flex-wrap items-center gap-2">
		<Button variant="outline" size="sm" disabled={reconcileMut.isPending} onclick={() => reconcileMut.mutate()}>{reconcileMut.isPending ? "Queuing…" : "Rebuild every route"}</Button>
		<Button variant="outline" size="sm" disabled={expiryMut.isPending} onclick={() => expiryMut.mutate()}>{expiryMut.isPending ? "Checking…" : "Run the certificate expiry check"}</Button>
		<Button variant="outline" size="sm" disabled={proxyVersionMut.isPending} onclick={() => proxyVersionMut.mutate()}>{proxyVersionMut.isPending ? "Checking…" : "Check proxy versions"}</Button>
	</div>
	{#if reconcileNote}<p role="status" class="text-sm text-muted-foreground">{reconcileNote}</p>{/if}
	{#if reconcileMut.error}<p role="alert" class="text-sm text-destructive">{reconcileMut.error}</p>{/if}
	{#if expiryReport}<p role="status" class="text-sm text-muted-foreground">Checked {expiryReport.checked} certificates: {expiryReport.expiring} expiring, {expiryReport.alerted} alerts sent.</p>{/if}
	{#if expiryMut.error}<p role="alert" class="text-sm text-destructive">{expiryMut.error}</p>{/if}
	{#if proxyVersionReport}<p role="status" class="text-sm text-muted-foreground">Checked {proxyVersionReport.checked} proxies: {proxyVersionReport.outdated} outdated.</p>{/if}
	{#if proxyVersionMut.error}<p role="alert" class="text-sm text-destructive">{proxyVersionMut.error}</p>{/if}
</section>

<section class={section} aria-labelledby="wildcard-domain">
	<h2 id="wildcard-domain" class="text-sm font-semibold">Wildcard domain</h2>
	{#if wildcard.data}<p class="text-sm text-muted-foreground">Default URLs are generated under {wildcard.data.effective_domain} ({wildcard.data.source === "server" ? "this server’s domain" : "the default"}).</p>{/if}
	<ResourceForm class="max-w-md" fields={wildcardFields} bind:values={wildcardValues} submitLabel="Save wildcard domain" pending={saveWildcardMut.isPending} error={saveWildcardMut.error} fieldErrors={saveWildcardMut.fields} onsubmit={(v) => saveWildcardMut.mutate(v)} />
</section>

{#if proxy.data?.proxy_type === "traefik"}
	<section class={section} aria-labelledby="issued-certificates">
		<h2 id="issued-certificates" class="text-sm font-semibold">Certificates Let's Encrypt issued</h2>
		<p class="text-sm text-muted-foreground">
			What Traefik holds in its <code class="font-mono text-xs">acme.json</code> on this server. A deleted certificate is asked for again when its domain is requested.
		</p>
		<ResourceTable
			columns={certificateColumns}
			rows={acme.data === null ? null : acme.data.certificates}
			loading={acme.isLoading}
			error={acme.error}
			emptyText={acme.data?.acme_file_exists === false ? "Let's Encrypt issued nothing on this server yet." : "No issued certificate."}
			onRetry={() => acme.refetch()}
		>
			{#snippet actions(certificate)}
				<Button
					variant="ghost"
					size="sm"
					class="text-destructive hover:text-destructive"
					onclick={() => (deletingCertificate = certificate)}
					aria-label="Delete the certificate of {certificate.main_domain}"
				>
					Delete
				</Button>
			{/snippet}
		</ResourceTable>
	</section>

	<section class={section} aria-labelledby="acme-snapshots">
	<h2 id="acme-snapshots" class="text-sm font-semibold">Snapshots of acme.json</h2>
	<p class="text-sm text-muted-foreground">Backups of the certificates file. Restoring replaces it and restarts Traefik; the current file is snapshotted first.</p>
	<div><Button variant="outline" size="sm" disabled={createSnapshotMut.isPending} onclick={() => createSnapshotMut.mutate()}>{createSnapshotMut.isPending ? "Snapshotting…" : "Snapshot now"}</Button></div>
	{#if createSnapshotMut.error}<p role="alert" class="text-sm text-destructive">{createSnapshotMut.error}</p>{/if}
	<ResourceTable columns={snapshotColumns} rows={snapshots.data?.map((snapshot) => ({ ...snapshot, id: snapshot.name })) ?? null} loading={snapshots.isLoading} error={snapshots.error} emptyText="No snapshot yet." onRetry={() => snapshots.refetch()}>
		{#snippet actions(snapshot)}
			<Button variant="outline" size="sm" aria-label="Restore snapshot {snapshot.name}" onclick={() => (snapshotToRestore = snapshot.name)}>Restore</Button>
			<Button variant="ghost" size="sm" class="text-destructive hover:text-destructive" aria-label="Delete snapshot {snapshot.name}" onclick={() => (snapshotToDelete = snapshot.name)}>Delete</Button>
		{/snippet}
	</ResourceTable>
	</section>
{/if}

<section class={section} aria-labelledby="traefik-discovery">
	<h2 id="traefik-discovery" class="text-sm font-semibold">Routers of an existing Traefik</h2>
	<p class="text-sm text-muted-foreground">Read the HTTP routers a Traefik on this server already holds, and import the ones you choose as domains.</p>
	<div><Button variant="outline" size="sm" disabled={readDiscoveryMut.isPending} onclick={() => readDiscoveryMut.mutate()}>{readDiscoveryMut.isPending ? "Reading…" : "Read the routers"}</Button></div>
	{#if readDiscoveryMut.error}<p role="alert" class="text-sm text-destructive">{readDiscoveryMut.error}</p>{/if}
	{#if discovered}
		<ResourceTable columns={routerColumns} rows={discovered.map((router) => ({ ...router, id: router.name }))} emptyText="The Traefik holds no HTTP router.">
			{#snippet actions(router)}
				{#if router.importable}<label class="flex items-center gap-2 text-sm"><input type="checkbox" class="size-4" checked={chosenRouters.has(router.name)} onchange={() => toggleRouter(router.name)} /> Import</label>{/if}
			{/snippet}
		</ResourceTable>
		<ResourceForm class="max-w-md" fields={importFields} bind:values={importValues} title="Import the chosen routers" submitLabel="Import routers" pending={importRoutersMut.isPending} error={importRoutersMut.error} fieldErrors={importRoutersMut.fields} onsubmit={(v) => importRoutersMut.mutate(v)} />
		{#if importNote}<p role="status" class="text-sm text-muted-foreground">{importNote}</p>{/if}
	{/if}
</section>

{#if !local}
	<section class={section} aria-labelledby="cloudflare-tunnel">
		<h2 id="cloudflare-tunnel" class="text-sm font-semibold">Cloudflare Tunnel</h2>
		<p class="text-sm text-muted-foreground">
			<code class="font-mono text-xs">cloudflared</code> runs on the server as a container Oxploy manages, from a token stored encrypted.
		</p>
		{#if tunnel.isLoading}
			<p role="status" class="text-sm text-muted-foreground">Loading…</p>
		{:else if tunnel.error}
			<p class="text-sm text-destructive">{tunnel.error}</p>
		{:else if tunnel.data}
			<dl class="grid gap-x-6 gap-y-1 text-sm sm:grid-cols-[auto_1fr]">
				<dt class="text-muted-foreground">Tunnel</dt>
				<dd>{tunnel.data.enabled ? "Enabled" : "Not enabled"}</dd>
				{#if tunnel.data.tunnel}
					<dt class="text-muted-foreground">Made at Cloudflare</dt>
					<dd>{tunnel.data.tunnel.name}{#if tunnel.data.tunnel.hostname} for {tunnel.data.tunnel.hostname.hostname}{/if}</dd>
				{/if}
				{#if tunnel.data.ssh_via_tunnel}
					<dt class="text-muted-foreground">SSH through the tunnel</dt>
					<dd>Yes, at {tunnel.data.ssh_hostname}</dd>
				{/if}
				{#if tunnel.data.container}
					<dt class="text-muted-foreground">Connector</dt>
					<dd>
						{tunnel.data.container.name}: {tunnel.data.container.status ?? "unknown"}{tunnel.data.container.health ? `, ${tunnel.data.container.health}` : ""}
					</dd>
				{/if}
			</dl>
			{#if tunnel.data.warning}
				<p role="alert" class="text-sm text-amber-600 dark:text-amber-400">{tunnel.data.warning}</p>
			{/if}
		{/if}

		{#if tunnelNote}
			<p role="status" class={verdict(tunnelNote.ok)}>{tunnelNote.text}</p>
		{/if}

		{#if tunnel.data?.enabled}
			<div class="flex flex-wrap gap-2">
				<Button variant="outline" size="sm" disabled={updateTunnelMut.isPending} onclick={() => updateTunnelMut.mutate()}>
					{updateTunnelMut.isPending ? "Updating…" : "Pull the image and replace the connector"}
				</Button>
				<Button variant="outline" size="sm" class="text-destructive hover:text-destructive" disabled={updateTunnelMut.isPending} onclick={() => (confirmDisableTunnel = true)}>
					Disable the tunnel
				</Button>
				{#if updateTunnelMut.error}
					<p role="alert" class="text-sm text-destructive">{updateTunnelMut.error}</p>
				{/if}
			</div>
		{:else if tunnel.data}
			<ResourceForm
				class="max-w-md"
				fields={tunnelFields}
				bind:values={tunnelValues}
				submitLabel="Enable"
				pendingLabel="Enabling…"
				pending={enableTunnelMut.isPending}
				error={enableTunnelMut.error}
				fieldErrors={enableTunnelMut.fields}
				onsubmit={() => enableTunnelMut.mutate()}
			/>
		{/if}
	</section>
{/if}

<section class={section} aria-labelledby="forward-auth">
	<h2 id="forward-auth" class="text-sm font-semibold">Forward auth</h2>
	<p class="text-sm text-muted-foreground">
		One auth service on the server signs users in through an SSO provider. A domain with forward auth on asks it about every request.
	</p>
	{#if forwardAuth.isLoading}
		<p role="status" class="text-sm text-muted-foreground">Loading…</p>
	{:else if forwardAuth.error}
		<div role="alert" class="flex flex-col items-start gap-2 text-sm">
			<p class="text-destructive">{forwardAuth.error}</p>
			<Button variant="outline" size="sm" onclick={() => forwardAuth.refetch()}>Retry</Button>
		</div>
	{:else if forwardAuth.data}
		<dl class="grid gap-x-6 gap-y-1 text-sm sm:grid-cols-[auto_1fr]">
			<dt class="text-muted-foreground">Auth service</dt>
			<dd>
				{#if forwardAuth.data.configured}
					Deployed{forwardAuth.data.container_status ? `, ${forwardAuth.data.container_status}` : ""}, at {forwardAuth.data.sign_in_url}
				{:else}
					Not deployed on this server
				{/if}
			</dd>
		</dl>
		{#if forwardAuth.data.error}
			<p role="alert" class="text-sm text-destructive">{forwardAuth.data.error}</p>
		{/if}
		{#if deployed?.dns_check?.warning}
			<p role="alert" class="text-sm text-amber-600 dark:text-amber-400">{deployed.dns_check.warning}</p>
		{:else if deployed?.dns_check}
			<p class="text-sm text-muted-foreground">{deployed.dns_check.message}</p>
		{/if}
		{#if deployed?.error}
			<p role="alert" class="text-sm text-destructive">{deployed.error}</p>
		{/if}
		{#if forwardAuth.data.protected_domains.length > 0}
			<ResourceTable
				columns={protectedColumns}
				rows={forwardAuth.data.protected_domains.map((protected_domain) => ({ ...protected_domain, id: protected_domain.domain_id }))}
			/>
		{/if}

		<SettingsForm
			title={forwardAuth.data.configured ? "Replace the auth service" : "Deploy the auth service"}
			fields={authFields}
			resource={authResource}
			read={readAuth}
			write={writeAuth}
			submitLabel={forwardAuth.data.configured ? "Replace" : "Deploy"}
			onSaved={(stored) => {
				// The pre-check of the auth domain is answered by a deploy alone, so it is kept from that answer.
				deployed = stored.status;
				void forwardAuth.refetch();
			}}
		/>

		{#if forwardAuth.data.configured}
			<div>
				<Button variant="outline" size="sm" class="text-destructive hover:text-destructive" onclick={() => (confirmRemoveAuth = true)}>
					Remove the auth service
				</Button>
				{#if removeAuthMut.error}
					<p role="alert" class="text-sm text-destructive">{removeAuthMut.error}</p>
				{/if}
			</div>
		{/if}
	{/if}
</section>

<Dialog open={confirmSwitch} onOpenChange={(open) => (confirmSwitch = open)}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Switch this server to {PROXY_LABELS[choice.proxy_type]}?</DialogTitle>
			<DialogDescription>
				The routing config of every application, every preview and the auth service on this server is written again for {PROXY_LABELS[choice.proxy_type]},
				and the proxy container is replaced: every site on it is unreachable for a few seconds.
				{#if choice.proxy_type === "none"}
					With no proxy of ours, nothing is written here, and you point your own proxy at each application.
				{/if}
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button disabled={switchMut.isPending} onclick={() => switchMut.mutate(choice.proxy_type)}>
				{switchMut.isPending ? "Switching…" : "Switch"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<Dialog open={deletingCertificate !== null} onOpenChange={(open) => { if (!open) deletingCertificate = null; }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Delete the certificate of {deletingCertificate?.main_domain}?</DialogTitle>
			<DialogDescription>
				Traefik holds a copy of <code class="font-mono text-xs">acme.json</code> before it is written again. Let's Encrypt issues a new certificate, within its rate limits, when the domain is requested next.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button
				variant="destructive"
				disabled={deleteCertificateMut.isPending}
				onclick={() => deletingCertificate && deleteCertificateMut.mutate(deletingCertificate)}
			>
				{deleteCertificateMut.isPending ? "Deleting…" : "Delete"}
			</Button>
			{#if deleteCertificateMut.error}
				<p role="alert" class="text-sm text-destructive">{deleteCertificateMut.error}</p>
			{/if}
		</DialogFooter>
	</DialogContent>
</Dialog>

<Dialog open={confirmDisableTunnel} onOpenChange={(open) => (confirmDisableTunnel = open)}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Disable the Cloudflare Tunnel?</DialogTitle>
			<DialogDescription>
				The connector is removed from the server and its token forgotten. A tunnel Oxploy made at Cloudflare is deleted there, with the record of its hostname.
				{#if tunnel.data?.ssh_via_tunnel}
					SSH no longer goes through it.
				{/if}
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button variant="destructive" disabled={disableTunnelMut.isPending} onclick={() => disableTunnelMut.mutate()}>
				{disableTunnelMut.isPending ? "Disabling…" : "Disable"}
			</Button>
			{#if disableTunnelMut.error}
				<p role="alert" class="text-sm text-destructive">{disableTunnelMut.error}</p>
			{/if}
		</DialogFooter>
	</DialogContent>
</Dialog>

<Dialog open={confirmRemoveAuth} onOpenChange={(open) => (confirmRemoveAuth = open)}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Remove the auth service?</DialogTitle>
			<DialogDescription>
				Every domain it protected on this server is open to everyone from then on. The sign-in provider itself is not changed.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button variant="destructive" disabled={removeAuthMut.isPending} onclick={() => removeAuthMut.mutate()}>
				{removeAuthMut.isPending ? "Removing…" : "Remove"}
			</Button>
			{#if removeAuthMut.error}
				<p role="alert" class="text-sm text-destructive">{removeAuthMut.error}</p>
			{/if}
		</DialogFooter>
	</DialogContent>
</Dialog>

<TypedConfirm
	open={snapshotToRestore !== null}
	title="Restore this snapshot?"
	description="It replaces acme.json and restarts Traefik. The current file is snapshotted first."
	expected={snapshotToRestore ?? ""}
	confirmLabel="Restore snapshot"
	pending={restoreSnapshotMut.isPending}
	error={restoreSnapshotMut.error}
	onconfirm={() => snapshotToRestore && restoreSnapshotMut.mutate(snapshotToRestore)}
	onopenchange={(open) => { if (!open) snapshotToRestore = null; }}
/>

<TypedConfirm
	open={snapshotToDelete !== null}
	title="Delete this snapshot?"
	description="Deleting a snapshot cannot be undone."
	expected={snapshotToDelete ?? ""}
	confirmLabel="Delete snapshot"
	pending={deleteSnapshotMut.isPending}
	error={deleteSnapshotMut.error}
	onconfirm={() => snapshotToDelete && deleteSnapshotMut.mutate(snapshotToDelete)}
	onopenchange={(open) => { if (!open) snapshotToDelete = null; }}
/>
