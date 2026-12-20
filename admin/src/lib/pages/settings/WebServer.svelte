<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Activity, Save, RotateCcw, RefreshCw, CheckCircle2, XCircle, X, Loader2, DatabaseBackup, Globe } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Textarea } from "$lib/components/ui/textarea";
	import { certificatesApi, serverSettingsApi, backupApi, type Backup } from "$lib/api/client";
	import MaturityLabel from "$lib/components/shared/MaturityLabel.svelte";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import TypedConfirm from "$lib/components/shared/TypedConfirm.svelte";

	let traefikConfig = $state("");
	let toast: { ok: boolean; message: string } | null = $state(null);

	const settings = useQuery(() => serverSettingsApi.get());
	const configQuery = useQuery(async () => {
		const res = await serverSettingsApi.getTraefikConfig();
		return res.config;
	});

	$effect(() => {
		if (configQuery.data !== null && traefikConfig === "") {
			traefikConfig = configQuery.data;
		}
	});

	function showToast(ok: boolean, message: string) {
		toast = { ok, message };
	}

	const saveConfigMut = useMutation(
		(config: string) => serverSettingsApi.updateTraefikConfig(config),
		{
			onSuccess: () => {
				showToast(true, "Traefik configuration saved successfully.");
			},
			onError: (err) => {
				showToast(false, `Failed to save: ${err}`);
			},
		},
	);

	const reloadTraefikMut = useMutation(
		() => serverSettingsApi.reloadTraefik(),
		{
			onSuccess: () => {
				showToast(true, "Traefik reloaded successfully.");
			},
			onError: (err) => {
				showToast(false, `Failed to reload Traefik: ${err}`);
			},
		},
	);

	// ── batch C state ──
	let domainHost = $state("");
	let leEmail = $state("");
	let httpsEnabled = $state(false);
	let portsValue = $state("80, 443");
	let traefikEnvText = $state("");
	let envLoading = $state(false);
	// Human reason the Traefik env editor is unavailable (e.g. Traefik not
	// installed) — renders an informative disabled state instead of a toast.
	let envUnavailable = $state<string | null>(null);

	$effect(() => {
		if (settings.data) {
			domainHost = settings.data.host ?? "";
			leEmail = settings.data.lets_encrypt_email ?? "";
			httpsEnabled = settings.data.https;
		}
	});

	const portsQuery = useQuery(() => serverSettingsApi.getTraefikPorts());
	$effect(() => {
		if (portsQuery.data) portsValue = portsQuery.data.ports.join(", ");
	});

	const backupsQuery = useQuery(() => backupApi.list());
	// Web-server backups are stored as BackupType::Database with
	// database_type "WebServer" (backup.rs) — service_type alone cannot
	// distinguish them (it is only ever "database" | "compose").
	let webserverBackups = $derived(
		(backupsQuery.data ?? []).filter((b: Backup) => b.database_type === "WebServer"),
	);

	const saveDomainMut = useMutation(
		() =>
			serverSettingsApi.updateWebDomain({
				host: domainHost.trim() || undefined,
				lets_encrypt_email: leEmail.trim() || undefined,
				https: httpsEnabled,
			}),
		{
			onSuccess: () => showToast(true, "Web domain saved."),
			onError: (err) => showToast(false, `Failed to save web domain: ${err}`),
		},
	);

	const savePortsMut = useMutation(
		() =>
			serverSettingsApi.updateTraefikPorts(
				portsValue.split(",").map((p) => Number(p.trim())).filter((n) => Number.isFinite(n) && n > 0),
			),
		{
			onSuccess: () => showToast(true, "Traefik ports saved."),
			onError: (err) => showToast(false, `Failed to save ports: ${err}`),
		},
	);

	const dashboardMut = useMutation(
		(enabled: boolean) => serverSettingsApi.toggleDashboard(enabled),
		{
			onSuccess: () => { showToast(true, "Dashboard preference saved."); settings.refetch(); },
			onError: (err) => showToast(false, `Failed: ${err}`),
		},
	);

	// The host port the panel is published on (PRX-013). Closing it is refused
	// unless this session came in through the panel's domain; the 422 says so.
	const panelPort = useQuery(() => serverSettingsApi.getPanelPort());
	const panelPortMut = useMutation(
		(enabled: boolean) => serverSettingsApi.setPanelPort(enabled),
		{
			onSuccess: (res) => {
				showToast(true, res.message);
				panelPort.refetch();
			},
			onError: (err) => showToast(false, `Failed: ${err}`),
		},
	);

	// Where the panel answers, and moving it (P17.S27, DOM-015/017/020/021).
	const panelDomain = useQuery(() => serverSettingsApi.getPanelDomain());
	const certificates = useQuery(() => certificatesApi.list());

	type PanelMoveValues = {
		host: string;
		https: boolean;
		certificate_type: string;
		certificate_id: string;
		create_dns_record: boolean;
	};

	let moveValues = $state<PanelMoveValues>({
		host: "",
		https: false,
		certificate_type: "letsencrypt",
		certificate_id: "",
		create_dns_record: true,
	});
	let movePrimed = $state(false);
	$effect(() => {
		const current = panelDomain.data;
		if (current && !movePrimed) {
			movePrimed = true;
			moveValues = {
				host: current.host ?? "",
				https: current.https,
				certificate_type: current.certificate_type,
				certificate_id: current.certificate_id ?? "",
				create_dns_record: true,
			};
		}
	});

	const moveFields = $derived<Field<PanelMoveValues>[]>([
		{
			kind: "text",
			name: "host",
			label: "Domain",
			required: true,
			placeholder: "oxploy.example.com",
			help: "A hostname, without a scheme or port. The panel answers at the new domain when it is saved.",
		},
		{ kind: "toggle", name: "https", label: "Serve over HTTPS" },
		{
			kind: "select",
			name: "certificate_type",
			label: "Certificate",
			options: [
				{ value: "letsencrypt", label: "Let's Encrypt" },
				{ value: "custom", label: "An uploaded certificate" },
				{ value: "none", label: "None (plain HTTP)" },
			],
		},
		{
			kind: "select",
			name: "certificate_id",
			label: "Uploaded certificate",
			options: [
				{ value: "", label: "None named" },
				...(certificates.data ?? []).map((certificate) => ({ value: certificate.id, label: certificate.name })),
			],
			help: "The certificate Caddy serves to this address, with the certificate type custom.",
		},
		{ kind: "toggle", name: "create_dns_record", label: "Make the DNS record at a provider whose zone covers it" },
	]);

	const addressColumns: Column<{ id: string; address: string }>[] = [
		{ label: "Address", value: (row) => row.address, class: "font-mono text-xs" },
	];

	let confirmMove = $state(false);
	const movePanelMut = useMutation(
		(v: PanelMoveValues) =>
			serverSettingsApi.setPanelDomain({
				host: v.host.trim(),
				https: v.https,
				certificate_type: v.certificate_type || undefined,
				certificate_id: v.certificate_type === "custom" ? v.certificate_id : undefined,
				create_dns_record: v.create_dns_record,
			}),
		{
			onSuccess: () => {
				confirmMove = false;
				showToast(true, "The panel was moved.");
				panelDomain.refetch();
				settings.refetch();
			},
		},
	);

	let addressToRemove = $state<string | null>(null);
	const removeAddressMut = useMutation(
		(host: string) => serverSettingsApi.removePanelAddress(host),
		{
			onSuccess: () => {
				addressToRemove = null;
				showToast(true, "The old address was removed.");
				panelDomain.refetch();
			},
		},
	);

	const manualBackupMut = useMutation(
		(id: string) => backupApi.manualWebserver(id),
		{
			onSuccess: () => showToast(true, "Web-server backup started."),
			onError: (err) => showToast(false, `Backup failed: ${err}`),
		},
	);

	const restoreMut = useMutation(
		(id: string) => backupApi.restoreWebserver(id),
		{
			onSuccess: () => showToast(true, "Web-server restore started."),
			onError: (err) => showToast(false, `Restore failed: ${err}`),
		},
	);

	async function loadTraefikEnv() {
		envLoading = true;
		try {
			const result = await serverSettingsApi.getTraefikEnv();
			traefikEnvText = (result.env ?? []).join("\n");
			envUnavailable = null;
		} catch (e) {
			envUnavailable = e instanceof Error ? e.message : "Failed to load Traefik env";
		} finally {
			envLoading = false;
		}
	}
	void loadTraefikEnv();

	const saveEnvMut = useMutation(
		() => {
			const env: Record<string, string> = {};
			for (const line of traefikEnvText.split("\n")) {
				const idx = line.indexOf("=");
				if (idx > 0) env[line.slice(0, idx).trim()] = line.slice(idx + 1).trim();
			}
			return serverSettingsApi.updateTraefikEnv(env);
		},
		{
			onSuccess: () => showToast(true, "Traefik env saved."),
			onError: (err) => showToast(false, `Failed to save env: ${err}`),
		},
	);

	function handleSave() {
		saveConfigMut.mutate(traefikConfig);
	}

	function handleReset() {
		if (configQuery.data !== null) {
			traefikConfig = configQuery.data;
		}
	}

	function handleReload() {
		reloadTraefikMut.mutate(undefined as any);
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Web Server</h1>
				<span class="text-xs text-muted-foreground flex items-center gap-2">
					<Activity class="size-3" /> Traefik Configuration
				</span>
				<a
					href="/api/v1/settings/openapi"
					target="_blank"
					rel="noreferrer"
					class="text-xs text-muted-foreground hover:text-foreground underline underline-offset-2"
				>
					API Docs (OpenAPI)
				</a>
				<MaturityLabel feature="openapi" class="sm:max-w-md" />
			</div>

			{#if settings.isLoading}
				<div class="animate-pulse flex flex-col gap-4">
					{#each Array(4) as _}
						<div class="h-10 bg-muted rounded"></div>
					{/each}
				</div>
			{:else if settings.data}
				<div class="flex flex-col gap-6 max-w-2xl">
					<!-- Web Domain panel (plan task 9): panel domain + letsencrypt -->
					<div class="flex flex-col gap-4">
						<h2 class="text-sm font-semibold flex items-center gap-2"><Globe class="size-4" /> Web Domain</h2>
						<div class="flex flex-col gap-2">
							<Label for="ws-host">Panel Domain (host)</Label>
							<Input id="ws-host" placeholder="oxploy.example.com" bind:value={domainHost} />
						</div>
						<div class="flex flex-col gap-2">
							<Label for="ws-le-email">Let's Encrypt Email</Label>
							<Input id="ws-le-email" type="email" placeholder="admin@example.com" bind:value={leEmail} />
						</div>
						<label class="flex items-center gap-2 text-sm">
							<input type="checkbox" class="accent-primary" bind:checked={httpsEnabled} />
							Enable HTTPS on the panel domain
						</label>
						<Button size="sm" class="w-fit" onclick={() => saveDomainMut.mutate(undefined)} disabled={saveDomainMut.isPending}>
							{saveDomainMut.isPending ? "Saving..." : "Save Web Domain"}
						</Button>
						{#if saveDomainMut.isError}
							<p class="text-xs text-destructive">{saveDomainMut.error}</p>
						{/if}
					</div>

<!-- Where the panel answers (P17.S27): addresses, nip.io name, move. -->
					<div class="flex flex-col gap-4">
						<h2 class="text-sm font-semibold flex items-center gap-2"><Globe class="size-4" /> Where the panel answers</h2>
						{#if panelDomain.isLoading}
							<p role="status" class="text-sm text-muted-foreground">Reading where the panel answers…</p>
						{:else if panelDomain.error}
							<p role="alert" class="text-sm text-destructive">{panelDomain.error}</p>
						{:else if panelDomain.data}
							{@const where = panelDomain.data}
							<p class="text-sm text-muted-foreground">
								{#if where.host}
								The panel answers at {where.host}{where.https ? " over HTTPS" : ""}, with certificate type {where.certificate_type}.
								{:else}
								The panel has no domain of its own{where.nip_io ? `; it is offered at ${where.nip_io}` : ""}.
								{/if}
							</p>
							<ResourceTable columns={addressColumns} rows={where.addresses.map((address) => ({ id: address, address }))} emptyText="The panel answers at no address.">
								{#snippet actions(entry)}
								{#if entry.address === where.host}
							<span class="text-xs text-muted-foreground">current</span>
								{:else}
							<Button variant="outline" size="sm" aria-label="Remove address {entry.address}" onclick={() => (addressToRemove = entry.address)}>Remove</Button>
								{/if}
								{/snippet}
							</ResourceTable>
							{#if where.error}<p role="alert" class="text-sm text-destructive">{where.error}</p>{/if}
							{#if where.managed_dns}<p class="text-xs text-muted-foreground">Its DNS record at {where.managed_dns.provider}: {where.managed_dns.message}</p>{/if}
						{/if}

						<ResourceForm
							fields={moveFields}
							bind:values={moveValues}
							title="Move the panel"
							description="Moving changes the address of the panel itself. You will be asked to confirm it."
							submitLabel="Move the panel…"
							pending={movePanelMut.isPending}
							error={movePanelMut.error}
							fieldErrors={movePanelMut.fields}
							onsubmit={() => (confirmMove = true)}
						/>
					</div>

					<div class="flex flex-col gap-4">
						<h2 class="text-sm font-semibold">Server Configuration</h2>
						<div class="flex flex-col gap-2">
							<Label>Server IP</Label>
							<Input placeholder="Auto-detected" value={settings.data.server_ip ?? ""} disabled />
						</div>
						<div class="flex flex-col gap-2">
							<Label for="ws-ports">Traefik Ports (comma-separated)</Label>
							<p class="text-xs text-muted-foreground">First port is the HTTP entry, second the HTTPS entry; saved ports persist and re-apply when the Traefik container is recreated.</p>
							<div class="flex items-center gap-2">
								<Input id="ws-ports" placeholder="80, 443" bind:value={portsValue} />
								<Button variant="outline" size="sm" onclick={() => savePortsMut.mutate(undefined)} disabled={savePortsMut.isPending}>
									{savePortsMut.isPending ? "Saving..." : "Save"}
								</Button>
							</div>
						</div>
					</div>

					<div class="flex flex-col gap-4">
						<h2 class="text-sm font-semibold">Features</h2>
						<div class="flex items-center justify-between py-2">
							<span class="text-sm">Traefik Dashboard</span>
							<button
								type="button"
								role="switch"
								aria-checked={settings.data.traefik_dashboard ?? false}
								aria-label="Toggle Traefik dashboard"
								class="relative inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full border-2 border-transparent shadow-sm transition-colors {(settings.data.traefik_dashboard ?? false) ? 'bg-primary' : 'bg-input'}"
								onclick={() => dashboardMut.mutate(!(settings.data?.traefik_dashboard ?? false))}
							>
								<span class="pointer-events-none block size-4 rounded-full bg-background shadow-lg ring-0 transition-transform {(settings.data.traefik_dashboard ?? false) ? 'translate-x-4' : 'translate-x-0'}"></span>
							</button>
						</div>
						<div class="flex items-center justify-between py-2">
							<span class="text-sm">Docker Cleanup Schedule</span>
							<span class="text-sm text-muted-foreground">{settings.data.enable_docker_cleanup ? "Enabled" : "Disabled"}</span>
						</div>
						<div class="flex items-center justify-between py-2">
							<span class="text-sm">Panel port</span>
							<button
								type="button"
								role="switch"
								aria-checked={panelPort.data?.enabled ?? false}
								aria-label="Toggle the panel port"
								class="relative inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full border-2 border-transparent shadow-sm transition-colors {(panelPort.data?.enabled ?? false) ? 'bg-primary' : 'bg-input'}"
								disabled={panelPortMut.isPending || !panelPort.data}
								onclick={() => panelPortMut.mutate(!(panelPort.data?.enabled ?? false))}
							>
								<span class="pointer-events-none block size-4 rounded-full bg-background shadow-lg ring-0 transition-transform {(panelPort.data?.enabled ?? false) ? 'translate-x-4' : 'translate-x-0'}"></span>
							</button>
						</div>
						<p class="text-xs text-muted-foreground">
							{#if panelPort.data?.enabled}
								Published on port {panelPort.data.port}. Close it only from the panel's domain{panelPort.data.panel_host ? ` (${panelPort.data.panel_host})` : ""}: the panel restarts without it.
							{:else if panelPort.data}
								Closed. Opening it publishes the panel again on port {panelPort.data.reopen_port}.
							{:else if panelPort.data === undefined}
								Reading the panel's container…
							{/if}
						</p>
						{#if panelPort.data?.error}
							<p class="text-xs text-destructive">{panelPort.data.error}</p>
						{/if}
					</div>

					<!-- Web-server backup/restore (plan task 9) -->
					<div class="flex flex-col gap-4">
						<h2 class="text-sm font-semibold flex items-center gap-2"><DatabaseBackup class="size-4" /> Web Server Backup</h2>
						{#if webserverBackups.length === 0}
							<p class="text-sm text-muted-foreground">
								No web-server backup schedule. Create one from an S3 destination to back up the Oxploy server data.
							</p>
						{:else}
							<div class="flex flex-col gap-2">
								{#each webserverBackups as backup (backup.id)}
									<div class="flex items-center justify-between rounded-lg border px-4 py-2.5">
										<div class="flex flex-col">
											<span class="text-sm font-medium font-mono">{backup.schedule ?? "Manual"}</span>
											<span class="text-xs text-muted-foreground">{backup.enabled ? "Enabled" : "Disabled"}</span>
										</div>
										<div class="flex gap-2">
											<Button variant="outline" size="sm" onclick={() => manualBackupMut.mutate(backup.id)} disabled={manualBackupMut.isPending}>
												{manualBackupMut.isPending ? "Backing up..." : "Backup now"}
											</Button>
											<Button variant="outline" size="sm" onclick={() => restoreMut.mutate(backup.id)} disabled={restoreMut.isPending}>
												{restoreMut.isPending ? "Restoring..." : "Restore"}
											</Button>
										</div>
									</div>
								{/each}
							</div>
						{/if}
						{#if manualBackupMut.error}
							<p class="text-xs text-destructive">{manualBackupMut.error}</p>
						{/if}
						{#if restoreMut.error}
							<p class="text-xs text-destructive">{restoreMut.error}</p>
						{/if}
					</div>

					<!-- Traefik env editor (plan task 17) -->
					<div class="flex flex-col gap-4">
						<h2 class="text-sm font-semibold">Traefik Environment Variables</h2>
						<p class="text-xs text-muted-foreground">
							Saved to the server's Traefik env file (traefik.env) and applied to the running Traefik container on save (merged with the DNS-challenge credentials); without a Traefik container the values apply at container creation.
						</p>
						{#if envUnavailable}
							<div class="flex flex-col items-center justify-center gap-2 py-8 text-center border border-amber-300/60 bg-amber-50/40 dark:border-amber-800/60 dark:bg-amber-950/20 rounded-lg px-4">
								<Globe class="size-6 text-muted-foreground/40" />
								<p class="text-sm text-muted-foreground max-w-md">{envUnavailable}</p>
								<Button variant="outline" size="sm" onclick={loadTraefikEnv} disabled={envLoading}>Retry</Button>
							</div>
						{:else}
							<textarea
								class="dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 min-h-[120px] rounded-lg border bg-transparent px-3 py-2 text-xs font-mono w-full outline-none resize-y"
								bind:value={traefikEnvText}
								placeholder="KEY=value per line"
								spellcheck="false"
							></textarea>
							<div class="flex gap-2">
								<Button variant="outline" size="sm" onclick={loadTraefikEnv} disabled={envLoading}>Reload</Button>
								<Button size="sm" onclick={() => saveEnvMut.mutate(undefined)} disabled={saveEnvMut.isPending}>
									{saveEnvMut.isPending ? "Saving..." : "Save Env"}
								</Button>
							</div>
						{/if}
					</div>

					<div class="flex flex-col gap-4">
						<div class="flex items-center justify-between">
							<h2 class="text-sm font-semibold">Traefik Dynamic Configuration</h2>
							<div class="flex items-center gap-2">
								<Button variant="outline" size="sm" onclick={handleReset} disabled={saveConfigMut.isPending}>
									<RotateCcw class="size-3.5" />
									Reset to Default
								</Button>
								<Button variant="outline" size="sm" onclick={handleReload} disabled={reloadTraefikMut.isPending}>
									{#if reloadTraefikMut.isPending}
										<Loader2 class="size-3.5 animate-spin" />
									{:else}
										<RefreshCw class="size-3.5" />
									{/if}
									Reload Traefik
								</Button>
								<Button size="sm" onclick={handleSave} disabled={saveConfigMut.isPending}>
									{#if saveConfigMut.isPending}
										<Loader2 class="size-3.5 animate-spin" />
									{:else}
										<Save class="size-3.5" />
									{/if}
									Save
								</Button>
							</div>
						</div>
						{#if configQuery.isLoading}
							<div class="animate-pulse h-64 bg-muted rounded-lg"></div>
						{:else}
							<Textarea
								class="font-mono text-xs min-h-[400px] resize-y"
								placeholder="# Traefik dynamic configuration (YAML)"
								bind:value={traefikConfig}
							/>
						{/if}
					</div>
				</div>
			{/if}
		</div>
	</Card>
</div>

<TypedConfirm
	open={confirmMove}
	title="Move the panel"
	description="The panel will answer at the new domain. This page may stop answering at the old one."
	expected={moveValues.host.trim() || "host"}
	confirmLabel="Move the panel"
	pending={movePanelMut.isPending}
	error={movePanelMut.error}
	onconfirm={() => movePanelMut.mutate(moveValues)}
	onopenchange={(open) => (confirmMove = open)}
/>

<TypedConfirm
	open={addressToRemove !== null}
	title="Remove an old address"
	description="The panel stops answering at this address."
	expected={addressToRemove ?? ""}
	confirmLabel="Remove address"
	pending={removeAddressMut.isPending}
	error={removeAddressMut.error}
	onconfirm={() => addressToRemove && removeAddressMut.mutate(addressToRemove)}
	onopenchange={(open) => { if (!open) addressToRemove = null; }}
/>

{#if toast}
	<div class="fixed bottom-4 right-4 z-50 flex items-center gap-2 px-4 py-3 rounded-lg shadow-lg border {toast.ok ? 'bg-emerald-50 border-emerald-200 text-emerald-700 dark:bg-emerald-950 dark:border-emerald-800 dark:text-emerald-300' : 'bg-red-50 border-red-200 text-red-700 dark:bg-red-950 dark:border-red-800 dark:text-red-300'}">
		{#if toast.ok}
			<CheckCircle2 class="size-4" />
		{:else}
			<XCircle class="size-4" />
		{/if}
		<span class="text-sm font-medium">{toast.message}</span>
		<Button variant="ghost" size="icon" class="size-6 ml-2" onclick={() => toast = null}>
			<X class="size-3" />
		</Button>
	</div>
{/if}
