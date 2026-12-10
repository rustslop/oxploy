<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import {
		certificatesApi,
		dnsProvidersApi,
		serverProxyApi,
		type AcmeCertificate,
		type AcmeCertificates,
		type CloudflareTunnel,
		type ForwardAuthStatus,
		type ProxySwitch,
		type ProxyType,
	} from "$lib/api/client";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import SettingsForm from "$lib/components/shared/SettingsForm.svelte";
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
	$effect(() => {
		if (proxy.data?.proxy_type === "traefik") void acme.refetch();
	});

	function expiry(certificate: AcmeCertificate): string | null {
		const days = certificate.expires_in_days;
		if (days === null || days === undefined) return certificate.expires_at;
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
	function said(answer: { message: string | null; warning: string | null }) {
		tunnelNote = { ok: answer.warning === null, text: [answer.message, answer.warning].filter(Boolean).join(" ") };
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
{/if}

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
				<Button variant="outline" size="sm" class="text-destructive hover:text-destructive" onclick={() => (confirmDisableTunnel = true)}>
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
