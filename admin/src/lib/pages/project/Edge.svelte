<script lang="ts">
	import { untrack } from "svelte";
	import { push } from "svelte-spa-router";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Shield, Trash2, Loader2, ArrowLeft, Play, RotateCcw } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Badge } from "$lib/components/ui/badge";
	import {
		Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger,
	} from "$lib/components/ui/dialog";
	import {
		edgeApi, applicationsApi, domainsApi,
		type EdgeRule, type Application,
	} from "$lib/api/client";

	// Edge security (P25): rules, attack mode, signatures, the access
	// gate, delivery and the asset cache — one table and one form per
	// concern, over the shared components (P17 rules).
	let { params }: { params: { projectId: string } } = $props();
	const projectId = $derived(params.projectId);

	const rules = useQuery(() => edgeApi.listRules(projectId));
	const settings = useQuery(() => edgeApi.getSettings(projectId));
	const hits = useQuery(() => edgeApi.hits(projectId));
	const apps = useQuery(() => applicationsApi.list());
	const domains = useQuery(() => domainsApi.list());

	const selectClass =
		"dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 rounded-lg border bg-transparent px-2.5 py-1 text-base transition-colors md:text-sm w-full min-w-0 outline-none";
	const areaClass =
		"dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 rounded-lg border bg-transparent px-2.5 py-1.5 text-xs font-mono w-full min-w-0 outline-none";

	function projectApps(list: Application[] | null): Application[] {
		return list ?? [];
	}

	// --- Rules -------------------------------------------------------------
	let ruleOpen = $state(false);
	let ruleName = $state("");
	let ruleMode = $state("enforce");
	let ruleEnabled = $state(true);
	let ruleExpr = $state(
		JSON.stringify(
			{
				id: "root", combinator: "all",
				children: [{ kind: "condition", id: "c1", field: "path", op: "starts_with", values: ["/admin"] }],
			},
			null, 2,
		),
	);
	let ruleAction = $state(JSON.stringify({ type: "block", status: 403, body: "" }, null, 2));
	let formError = $state("");

	function isRecord(value: unknown): value is Record<string, unknown> {
		return typeof value === "object" && value !== null && !Array.isArray(value);
	}
	function parseJson(text: string, what: string): Record<string, unknown> {
		try {
			const value: unknown = JSON.parse(text);
			if (!isRecord(value)) throw new Error(`${what} must be a JSON object`);
			return value;
		} catch (error) {
			if (error instanceof Error && error.message.endsWith("must be a JSON object")) throw error;
			throw new Error(`${what} is not valid JSON`);
		}
	}

	const createRule = useMutation(
		() =>
			edgeApi.createRule(projectId, {
				name: ruleName.trim(),
				enabled: ruleEnabled,
				mode: ruleMode,
				expression: parseJson(ruleExpr, "The expression"),
				action: parseJson(ruleAction, "The action"),
			}),
		{
			onSuccess: () => {
				ruleOpen = false;
				ruleName = "";
				formError = "";
				rules.refetch();
			},
			onError: (error) => {
				formError = error || "The rule was refused";
			},
		},
	);

	const deleteRule = useMutation((id: string) => edgeApi.deleteRule(projectId, id), {
		onSuccess: () => rules.refetch(),
	});

	// --- Dry run -----------------------------------------------------------
	let sample = $state(JSON.stringify({ host: "app.example.com", path: "/admin", method: "GET" }, null, 2));
	let dryResult = $state("");
	const dryRun = useMutation(
		() => edgeApi.evaluate(projectId, { sample: parseJson(sample, "The sample") }),
		{
			onSuccess: (data) => {
				dryResult = JSON.stringify(data, null, 2);
			},
			onError: (error) => {
				dryResult = error || "The dry run failed";
			},
		},
	);

	// --- Settings ----------------------------------------------------------
	let failOpen = $state(true);
	let attackOn = $state(false);
	let difficulty = $state(14);
	let sigMode = $state("off");
	let geoipPath = $state("");
	let cacheOn = $state(false);
	let cacheTtl = $state(3600);
	let settingsLoadedFor = $state("");
	$effect(() => {
		if (settings.data && settingsLoadedFor !== projectId) {
			settingsLoadedFor = projectId;
			failOpen = settings.data.fail_open;
			attackOn = settings.data.attack_mode_enabled;
			difficulty = settings.data.attack_difficulty;
			sigMode = settings.data.signature_mode;
			geoipPath = settings.data.geoip_path ?? "";
			cacheOn = settings.data.cache_enabled;
			cacheTtl = settings.data.cache_ttl_secs;
		}
	});
	const saveSettings = useMutation(
		() =>
			edgeApi.updateSettings(projectId, {
				fail_open: failOpen,
				attack_mode_enabled: attackOn,
				attack_difficulty: difficulty,
				signature_mode: sigMode,
				geoip_path: geoipPath,
				cache_enabled: cacheOn,
				cache_ttl_secs: cacheTtl,
			}),
		{ onSuccess: () => settings.refetch() },
	);
	const purge = useMutation(() => edgeApi.purgeCache(projectId), {
		onSuccess: () => {
			settings.refetch();
			hits.refetch();
		},
	});

	// --- Access gate ---------------------------------------------------------
	let gateAppId = $state("");
	let gateMode = $state("panel");
	let gateEnabled = $state(true);
	let gateProvider = $state("");
	let gateTeam = $state("");
	let gateAudience = $state("");
	let gateEmails = $state("");
	let gateGroups = $state("");
	let gateLoadedFor = $state("");
	const gate = useQuery(async () =>
		gateAppId
			? edgeApi.getGate(gateAppId)
			: {
					configured: false,
					application_id: "",
					enabled: false,
					mode: null,
					provider_id: null,
					team_domain: null,
					audience: null,
					allow_emails: [],
					allow_groups: [],
				},
	);
	let lastGateApp = "";
	$effect(() => {
		const id = gateAppId;
		if (!id || id === lastGateApp) return;
		lastGateApp = id;
		gateLoadedFor = "";
		untrack(() => void gate.refetch());
	});
	$effect(() => {
		if (gate.data && gateLoadedFor !== gateAppId) {
			gateLoadedFor = gateAppId;
			gateMode = gate.data.mode ?? "panel";
			gateEnabled = gate.data.enabled;
			gateProvider = gate.data.provider_id ?? "";
			gateTeam = gate.data.team_domain ?? "";
			gateAudience = gate.data.audience ?? "";
			gateEmails = gate.data.allow_emails.join("\n");
			gateGroups = gate.data.allow_groups.join("\n");
		}
	});
	const saveGate = useMutation(
		() =>
			edgeApi.putGate(gateAppId, {
				enabled: gateEnabled,
				mode: gateMode,
				provider_id: gateProvider.trim() || null,
				team_domain: gateTeam.trim() || null,
				audience: gateAudience.trim() || null,
				allow_emails: gateEmails.split("\n").map((line) => line.trim()).filter(Boolean),
				allow_groups: gateGroups.split("\n").map((line) => line.trim()).filter(Boolean),
			}),
		{ onSuccess: () => gate.refetch() },
	);
	const removeGate = useMutation(() => edgeApi.removeGate(gateAppId), {
		onSuccess: () => gate.refetch(),
	});
	let signOutText = $state("");
	const gateSignOut = useMutation(() => edgeApi.gateSignOut(gateAppId), {
		onSuccess: (data) => {
			signOutText = JSON.stringify(data, null, 2);
		},
	});

	// --- Delivery ------------------------------------------------------------
	let deliveryDomainId = $state("");
	let deliveryProfile = $state("direct");
	let deliveryConnector = $state("");
	let deliveryUpstream = $state("");
	let deliveryText = $state("");
	const delivery = useQuery(async () => (deliveryDomainId ? edgeApi.getDelivery(deliveryDomainId) : null));
	let lastDeliveryDomain = "";
	$effect(() => {
		const id = deliveryDomainId;
		if (!id || id === lastDeliveryDomain) return;
		lastDeliveryDomain = id;
		untrack(() => void delivery.refetch());
	});
	$effect(() => {
		if (delivery.data) {
			deliveryProfile = delivery.data.profile;
			deliveryConnector = delivery.data.connector ?? "";
			deliveryUpstream = delivery.data.upstream ?? "";
			deliveryText = `${delivery.data.check_status}: ${delivery.data.check_detail}`;
		}
	});
	const saveDelivery = useMutation(
		() =>
			edgeApi.updateDelivery(deliveryDomainId, {
				profile: deliveryProfile,
				connector: deliveryConnector || null,
				upstream: deliveryUpstream.trim() || null,
			}),
		{
			onSuccess: (data) => {
				deliveryText = `${data.check_status}: ${data.check_detail}`;
			},
			onError: (error) => {
				deliveryText = error || "The delivery was refused";
			},
		},
	);

	function appLabel(app: Application): string {
		return app.name;
	}
	function ruleKind(rule: EdgeRule): string {
		return rule.mode;
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl max-w-5xl mx-auto">
		<div class="rounded-xl bg-background shadow-md">
			<div class="flex flex-wrap items-center justify-between gap-4 p-6">
				<div class="flex-1 p-0 flex flex-col gap-1.5">
					<h1 class="text-xl font-semibold flex flex-row gap-2">
						<Shield class="size-6 text-muted-foreground self-center" />
						Edge security
					</h1>
					<p class="text-sm text-muted-foreground">
						Rules, attack mode, signatures, the access gate, delivery and caching for this project's apps.
					</p>
				</div>
				<Button variant="outline" onclick={() => push("/dashboard/projects")}>
					<ArrowLeft class="size-4" /> Projects
				</Button>
			</div>

			<!-- Rules -->
			<div class="flex flex-col gap-4 py-6 px-6 border-t">
				<div class="flex items-center justify-between">
					<h2 class="font-medium">Edge rules</h2>
					<Dialog open={ruleOpen} onOpenChange={(v) => (ruleOpen = v)}>
						<DialogTrigger><Button><Shield class="size-4" /> Add rule</Button></DialogTrigger>
						<DialogContent class="sm:max-w-lg">
							<DialogHeader>
								<DialogTitle>Add an edge rule</DialogTitle>
								<DialogDescription>When the expression matches, the action runs on the request path. A bad rule is refused with a 422.</DialogDescription>
							</DialogHeader>
							<div class="flex flex-col gap-3 py-2">
								<div class="flex flex-col gap-1.5">
									<Label for="rule-name">Name</Label>
									<Input id="rule-name" bind:value={ruleName} placeholder="Block the admin path" />
								</div>
								<div class="grid grid-cols-2 gap-3">
									<div class="flex flex-col gap-1.5">
										<Label for="rule-mode">Mode</Label>
										<select id="rule-mode" class={selectClass} bind:value={ruleMode}>
											<option value="enforce">Enforce</option>
											<option value="log_only">Log only</option>
										</select>
									</div>
									<label class="flex items-end gap-2 text-sm pb-1">
										<input type="checkbox" class="accent-primary" bind:checked={ruleEnabled} />
										Enabled
									</label>
								</div>
								<div class="flex flex-col gap-1.5">
									<Label for="rule-expr">Expression (JSON)</Label>
									<textarea id="rule-expr" class={areaClass} rows="6" bind:value={ruleExpr}></textarea>
								</div>
								<div class="flex flex-col gap-1.5">
									<Label for="rule-action">Action (JSON)</Label>
									<textarea id="rule-action" class={areaClass} rows="3" bind:value={ruleAction}></textarea>
								</div>
								{#if formError}<p class="text-sm text-red-500">{formError}</p>{/if}
							</div>
							<DialogFooter>
								<Button onclick={() => createRule.mutate(undefined)} disabled={!ruleName.trim() || createRule.isPending}>
									{createRule.isPending ? "Adding…" : "Add rule"}
								</Button>
							</DialogFooter>
						</DialogContent>
					</Dialog>
				</div>
				{#if rules.isLoading}
					<div class="flex justify-center py-8"><Loader2 class="animate-spin size-5" /></div>
				{:else if !rules.data?.length}
					<p class="text-sm text-muted-foreground">No rules yet. Add one to allow, block, redirect, rewrite or challenge matching requests.</p>
				{:else}
					<div class="rounded-md border overflow-x-auto">
						<table class="w-full caption-bottom text-sm">
							<thead class="[&_tr]:border-b">
								<tr class="border-t bg-muted/50 font-medium [&>tr]:last:border-b-0">
									<th class="h-12 px-4 text-left align-middle">Name</th>
									<th class="h-12 px-4 text-left align-middle">Description</th>
									<th class="h-12 px-4 text-left align-middle">Mode</th>
									<th class="h-12 px-4 text-left align-middle">Enabled</th>
									<th class="h-12 px-4 text-right align-middle">Actions</th>
								</tr>
							</thead>
							<tbody class="[&_tr:last-child]:border-0">
								{#each rules.data ?? [] as rule (rule.id)}
									<tr class="border-b transition-colors hover:bg-muted/50">
										<td class="p-4 align-middle whitespace-nowrap font-medium">{rule.name}</td>
										<td class="p-4 align-middle text-muted-foreground">{rule.description}</td>
										<td class="p-4 align-middle"><Badge variant="outline">{ruleKind(rule)}</Badge></td>
										<td class="p-4 align-middle">{rule.enabled ? "yes" : "no"}</td>
										<td class="p-4 align-middle whitespace-nowrap text-right">
											<Button variant="ghost" size="icon" class="text-muted-foreground hover:bg-red-500/10 hover:text-red-500" onclick={() => deleteRule.mutate(rule.id)} disabled={deleteRule.isPending} aria-label="Delete rule">
												<Trash2 class="size-4" />
											</Button>
										</td>
									</tr>
								{/each}
							</tbody>
						</table>
					</div>
				{/if}

				<div class="flex flex-col gap-2">
					<Label for="dry-sample">Dry run (sample request as JSON)</Label>
					<textarea id="dry-sample" class={areaClass} rows="4" bind:value={sample}></textarea>
					<div>
						<Button variant="outline" onclick={() => dryRun.mutate(undefined)} disabled={dryRun.isPending}>
							<Play class="size-4" /> Evaluate
						</Button>
					</div>
					{#if dryResult}<pre class="text-xs font-mono whitespace-pre-wrap rounded-md border p-3 overflow-x-auto">{dryResult}</pre>{/if}
				</div>
			</div>

			<!-- Settings -->
			<div class="flex flex-col gap-4 py-6 px-6 border-t">
				<h2 class="font-medium">Protection settings</h2>
				<div class="grid grid-cols-1 md:grid-cols-2 gap-4">
					<label class="flex items-center gap-2 text-sm">
						<input type="checkbox" class="accent-primary" bind:checked={failOpen} />
						Fail open when edge checks cannot decide
					</label>
					<label class="flex items-center gap-2 text-sm">
						<input type="checkbox" class="accent-primary" bind:checked={attackOn} />
						Attack mode (proof-of-work challenge)
					</label>
					<div class="flex flex-col gap-1.5">
						<Label for="difficulty">Attack difficulty (1–24)</Label>
						<Input id="difficulty" type="number" min="1" max="24" bind:value={difficulty} />
					</div>
					<div class="flex flex-col gap-1.5">
						<Label for="sig-mode">Known exploit signatures</Label>
						<select id="sig-mode" class={selectClass} bind:value={sigMode}>
							<option value="off">Off</option>
							<option value="log_only">Log only</option>
							<option value="block">Block</option>
						</select>
					</div>
					<div class="flex flex-col gap-1.5">
						<Label for="geoip">GeoIP file path (CSV the country rules read)</Label>
						<Input id="geoip" bind:value={geoipPath} placeholder="/var/lib/oxploy/geoip.csv" />
					</div>
					<label class="flex items-center gap-2 text-sm">
						<input type="checkbox" class="accent-primary" bind:checked={cacheOn} />
						Asset cache for this project
					</label>
					<div class="flex flex-col gap-1.5">
						<Label for="cache-ttl">Cache TTL (seconds)</Label>
						<Input id="cache-ttl" type="number" min="0" bind:value={cacheTtl} />
					</div>
					<p class="text-sm text-muted-foreground self-end">
						Cache version: {settings.data?.cache_version ?? 0}
					</p>
				</div>
				<div class="flex gap-2">
					<Button onclick={() => saveSettings.mutate(undefined)} disabled={saveSettings.isPending}>
						{saveSettings.isPending ? "Saving…" : "Save settings"}
					</Button>
					<Button variant="outline" onclick={() => purge.mutate(undefined)} disabled={purge.isPending}>
						<RotateCcw class="size-4" /> Purge cache
					</Button>
				</div>
				{#if saveSettings.error}<p class="text-sm text-red-500">{String(saveSettings.error)}</p>{/if}
			</div>

			<!-- Access gate -->
			<div class="flex flex-col gap-4 py-6 px-6 border-t">
				<h2 class="font-medium">Access gate</h2>
				<div class="flex flex-col gap-1.5 max-w-md">
					<Label for="gate-app">Application</Label>
					<select id="gate-app" class={selectClass} bind:value={gateAppId}>
						<option value="">Select an application…</option>
						{#each projectApps(apps.data) as app (app.id)}
							<option value={app.id}>{appLabel(app)}</option>
						{/each}
					</select>
				</div>
				{#if gateAppId}
					<div class="grid grid-cols-1 md:grid-cols-2 gap-4">
						<div class="flex flex-col gap-1.5">
							<Label for="gate-mode">Sign-in (mode)</Label>
							<select id="gate-mode" class={selectClass} bind:value={gateMode}>
								<option value="panel">Oxploy sign-in (incl. panel SSO/OIDC)</option>
								<option value="cloudflare_access">Cloudflare Access</option>
							</select>
						</div>
						<label class="flex items-center gap-2 text-sm">
							<input type="checkbox" class="accent-primary" bind:checked={gateEnabled} />
							Gate enabled
						</label>
						<div class="flex flex-col gap-1.5">
							<Label for="gate-provider">SSO provider slug (optional)</Label>
							<Input id="gate-provider" bind:value={gateProvider} placeholder="e.g. keycloak" />
						</div>
						<div class="flex flex-col gap-1.5">
							<Label for="gate-team">Cloudflare team domain</Label>
							<Input id="gate-team" bind:value={gateTeam} placeholder="team.cloudflareaccess.com" />
						</div>
						<div class="flex flex-col gap-1.5">
							<Label for="gate-aud">Cloudflare audience (AUD)</Label>
							<Input id="gate-aud" bind:value={gateAudience} />
						</div>
						<div class="flex flex-col gap-1.5">
							<Label for="gate-emails">Allowed emails, one per line (<span class="font-mono">*@domain</span> works)</Label>
							<textarea id="gate-emails" class={areaClass} rows="3" bind:value={gateEmails}></textarea>
						</div>
						<div class="flex flex-col gap-1.5">
							<Label for="gate-groups">Allowed groups, one per line</Label>
							<textarea id="gate-groups" class={areaClass} rows="3" bind:value={gateGroups}></textarea>
						</div>
					</div>
					<div class="flex flex-wrap gap-2">
						<Button onclick={() => saveGate.mutate(undefined)} disabled={saveGate.isPending}>
							{saveGate.isPending ? "Saving…" : "Save gate"}
						</Button>
						<Button variant="outline" onclick={() => removeGate.mutate(undefined)} disabled={removeGate.isPending}>
							Remove gate
						</Button>
						<Button variant="outline" onclick={() => gateSignOut.mutate(undefined)} disabled={gateSignOut.isPending}>
							Sign-out URLs
						</Button>
					</div>
					{#if signOutText}<pre class="text-xs font-mono whitespace-pre-wrap rounded-md border p-3 overflow-x-auto">{signOutText}</pre>{/if}
					{#if saveGate.error}<p class="text-sm text-red-500">{String(saveGate.error)}</p>{/if}
				{/if}
			</div>

			<!-- Delivery -->
			<div class="flex flex-col gap-4 py-6 px-6 border-t">
				<h2 class="font-medium">Delivery</h2>
				<div class="flex flex-col gap-1.5 max-w-md">
					<Label for="delivery-domain">Domain</Label>
					<select id="delivery-domain" class={selectClass} bind:value={deliveryDomainId}>
						<option value="">Select a domain…</option>
						{#each domains.data ?? [] as domain (domain.id)}
							<option value={domain.id}>{domain.host}</option>
						{/each}
					</select>
				</div>
				{#if deliveryDomainId}
					<div class="grid grid-cols-1 md:grid-cols-2 gap-4">
						<div class="flex flex-col gap-1.5">
							<Label for="delivery-profile">Profile</Label>
							<select id="delivery-profile" class={selectClass} bind:value={deliveryProfile}>
								<option value="direct">Direct</option>
								<option value="tunnel">Tunnel (Cloudflare)</option>
								<option value="connector">Connector</option>
							</select>
						</div>
						<div class="flex flex-col gap-1.5">
							<Label for="delivery-connector">Connector</Label>
							<select id="delivery-connector" class={selectClass} bind:value={deliveryConnector}>
								<option value="">None</option>
								<option value="cloudflare_tunnel">Cloudflare Tunnel</option>
								<option value="tailscale">Tailscale Funnel</option>
								<option value="ngrok">ngrok</option>
								<option value="custom">Custom upstream</option>
							</select>
						</div>
						<div class="flex flex-col gap-1.5">
							<Label for="delivery-upstream">Custom upstream URL</Label>
							<Input id="delivery-upstream" bind:value={deliveryUpstream} placeholder="https://relay.example.com" />
						</div>
					</div>
					<div>
						<Button onclick={() => saveDelivery.mutate(undefined)} disabled={saveDelivery.isPending}>
							{saveDelivery.isPending ? "Saving…" : "Save delivery"}
						</Button>
					</div>
					{#if deliveryText}<p class="text-sm text-muted-foreground">{deliveryText}</p>{/if}
				{/if}
			</div>

			<!-- Hits -->
			<div class="flex flex-col gap-4 py-6 px-6 border-t">
				<h2 class="font-medium">Recent hits</h2>
				{#if !hits.data?.length}
					<p class="text-sm text-muted-foreground">Nothing recorded yet (log-only rules, signature hits, challenges and purges land here).</p>
				{:else}
					<ul class="flex flex-col gap-1 text-sm">
						{#each hits.data ?? [] as hit (hit.id)}
							<li class="flex flex-wrap gap-2 items-baseline">
								<Badge variant="outline">{hit.kind}</Badge>
								<span class="font-mono text-xs">{hit.name}</span>
								<span class="text-muted-foreground">{hit.decision}</span>
								<span class="text-muted-foreground font-mono text-xs">{hit.path ?? ""}</span>
								<span class="text-muted-foreground text-xs">{hit.created_at}</span>
							</li>
						{/each}
					</ul>
				{/if}
			</div>
		</div>
	</Card>
</div>
