<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Mail, Key, Database, Flag, ToggleLeft } from "lucide-svelte";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import { projectsApi, appServicesApi, emailSuppressionsApi, type EmailSuppression, type AppEmailMessage, type AppFlag, type AppServiceSettings } from "$lib/api/client";

	let projectId = $state("");
	const projectsQuery = useQuery(() => projectsApi.list());
	$effect(() => {
		if (!projectId && projectsQuery.data && projectsQuery.data.length > 0) projectId = projectsQuery.data[0].id;
	});

	const settingsQuery = useQuery(() => appServicesApi.settings(projectId));
	const messagesQuery = useQuery(() => appServicesApi.listMessages(projectId));
	const flagsQuery = useQuery(() => appServicesApi.listFlags(projectId));
	const kvQuery = useQuery(() => appServicesApi.listKv(projectId));
	const blobQuery = useQuery(() => appServicesApi.listBlob(projectId));

	let form = $state<AppServiceSettings | null>(null);
	$effect(() => { if (settingsQuery.data) form = { ...settingsQuery.data }; });
	let freshToken = $state<string | null>(null);
	let note = $state<string | null>(null);

	const saveMut = useMutation(
		() => {
			if (!form) throw new Error("No settings loaded.");
			return appServicesApi.updateSettings(projectId, {
				enabled: form.enabled,
				kv_enabled: form.kv_enabled,
				blob_enabled: form.blob_enabled,
				email_enabled: form.email_enabled,
				email_provider: form.email_provider,
				smtp_host: form.smtp_host,
				smtp_port: form.smtp_port,
				smtp_username: form.smtp_username,
				smtp_use_tls: form.smtp_use_tls,
				from_email: form.from_email,
				from_name: form.from_name,
				email_domain: form.email_domain,
				dkim_selector: form.dkim_selector,
				tracking_enabled: form.tracking_enabled,
				ses_sns_topic_arn: form.ses_sns_topic_arn,
			});
		},
		{ onSuccess: (r) => { if (r.service_token) freshToken = r.service_token; note = "Saved."; settingsQuery.refetch(); }, onError: (e) => (note = e) },
	);

	const rotateMut = useMutation(
		() => appServicesApi.updateSettings(projectId, { rotate_token: true }),
		{ onSuccess: (r) => { if (r.service_token) freshToken = r.service_token; note = "Token rotated."; settingsQuery.refetch(); }, onError: (e) => (note = e) },
	);

	let dkimOverwrite = false;
	const dkimMut = useMutation(() => appServicesApi.generateDkim(projectId, dkimOverwrite), {
		onSuccess: (r) => { dkimOverwrite = false; note = `DKIM DNS: ${r.dns_name} = ${r.dns_value}`; settingsQuery.refetch(); },
		onError: (e) => {
			note = e;
			if (!dkimOverwrite && e.includes("not made by Oxploy") && window.confirm(`${e}\n\nReplace the record?`)) {
				dkimOverwrite = true;
				dkimMut.mutate();
			} else {
				dkimOverwrite = false;
			}
		},
	});

	let to = $state(""); let subject = $state(""); let text = $state("");
	const sendMut = useMutation(() => appServicesApi.sendMessage(projectId, { to, subject, text }), {
		onSuccess: () => { to = ""; subject = ""; text = ""; note = "Message sent."; messagesQuery.refetch(); },
		onError: (e) => (note = e),
	});

	const suppressionsQuery = useQuery(() => emailSuppressionsApi.list());
	let suppressEmail = $state("");
	const addSuppressionMut = useMutation(() => emailSuppressionsApi.add(suppressEmail), {
		onSuccess: () => { suppressEmail = ""; suppressionsQuery.refetch(); }, onError: (e) => (note = e),
	});
	let removingId = "";
	const removeSuppressionMut = useMutation(() => emailSuppressionsApi.remove(removingId), {
		onSuccess: () => suppressionsQuery.refetch(), onError: (e) => (note = e),
	});
	const suppressionCols: Column<EmailSuppression>[] = [
		{ label: "Email", value: (r) => r.email },
		{ label: "Reason", value: (r) => r.reason },
		{ label: "Detail", value: (r) => r.detail },
		{ label: "Added", value: (r) => r.created_at, class: "font-mono text-xs" },
	];

	let flagKey = $state(""); let flagEnv = $state("production"); let flagKind = $state("boolean"); let flagPct = $state(50);
	const createFlagMut = useMutation(() => appServicesApi.createFlag(projectId, { key: flagKey, environment: flagEnv, kind: flagKind, enabled: true, percentage: flagPct }), {
		onSuccess: () => { flagKey = ""; flagsQuery.refetch(); }, onError: (e) => (note = e),
	});

	const msgCols: Column<AppEmailMessage>[] = [
		{ label: "To", value: (r) => r.to },
		{ label: "Subject", value: (r) => r.subject },
		{ label: "Status", value: (r) => r.status },
		{ label: "Tracking", value: (r) => (r.tracking_enabled ? "on" : "off") },
		{ label: "When", value: (r) => r.created_at, class: "font-mono text-xs" },
	];
	const flagCols: Column<AppFlag>[] = [
		{ label: "Key", value: (r) => r.key, class: "font-mono text-xs" },
		{ label: "Env", value: (r) => r.environment },
		{ label: "Kind", value: (r) => r.kind },
		{ label: "Enabled", value: (r) => (r.enabled ? "yes" : "no") },
		{ label: "Pct", value: (r) => r.percentage },
	];
</script>

<div class="space-y-6">
	<div class="flex items-center gap-2">
		<Database class="h-5 w-5" />
		<h1 class="text-xl font-semibold">App services</h1>
	</div>

	{#if note}<div class="text-sm text-muted-foreground">{note}</div>{/if}

	<Card class="p-4 space-y-3">
		<div class="font-medium">Project</div>
		<select class="border rounded px-2 py-1 text-sm" bind:value={projectId}>
			{#each projectsQuery.data ?? [] as p}<option value={p.id}>{p.name}</option>{/each}
		</select>
	</Card>

	{#if form}
	<Card class="p-4 space-y-4">
		<div class="font-medium">Settings</div>
		<div class="grid grid-cols-2 gap-3 text-sm">
			<label class="flex items-center gap-2"><input type="checkbox" bind:checked={form.enabled} /> Services enabled</label>
			<label class="flex items-center gap-2"><input type="checkbox" bind:checked={form.email_enabled} /> Email enabled</label>
			<label class="flex items-center gap-2"><input type="checkbox" bind:checked={form.kv_enabled} /> KV enabled</label>
			<label class="flex items-center gap-2"><input type="checkbox" bind:checked={form.blob_enabled} /> Blob enabled</label>
			<label class="flex items-center gap-2"><input type="checkbox" bind:checked={form.tracking_enabled} /> Email tracking (off by default)</label>
		</div>
		<div class="grid grid-cols-2 gap-3">
			<div><Label>SMTP host</Label><Input bind:value={form.smtp_host} /></div>
			<div><Label>SMTP port</Label><Input type="number" bind:value={form.smtp_port} /></div>
			<div><Label>SMTP username</Label><Input bind:value={form.smtp_username} /></div>
			<div><Label>From email</Label><Input bind:value={form.from_email} /></div>
			<div><Label>From name</Label><Input bind:value={form.from_name} /></div>
			<div><Label>Email domain</Label><Input bind:value={form.email_domain} /></div>
			<div><Label>DKIM selector</Label><Input bind:value={form.dkim_selector} /></div>
			<div><Label>Email provider</Label><Input bind:value={form.email_provider} placeholder="smtp or ses" /></div>
			<div class="col-span-2"><Label>SES bounce SNS topic ARN</Label><Input bind:value={form.ses_sns_topic_arn} placeholder="arn:aws:sns:region:account:topic" /></div>
		</div>
		<div class="flex gap-2">
			<Button onclick={() => saveMut.mutate()} disabled={saveMut.isPending}>Save</Button>
			<Button variant="outline" onclick={() => rotateMut.mutate()} disabled={rotateMut.isPending}>Rotate service token</Button>
			<Button variant="outline" onclick={() => dkimMut.mutate()} disabled={dkimMut.isPending}>Generate DKIM</Button>
		</div>
		{#if freshToken}
			<div class="text-sm"><span class="font-medium">Service token (shown once):</span> <code class="font-mono break-all">{freshToken}</code></div>
		{/if}
		<div class="text-xs text-muted-foreground">KV quota: {form.kv_used_bytes}/{form.kv_quota_bytes} bytes. Blob quota: {form.blob_used_bytes}/{form.blob_quota_bytes} bytes.</div>
	</Card>
	{/if}

	<Card class="p-4 space-y-3">
		<div class="font-medium flex items-center gap-2"><Mail class="h-4 w-4" />Send test email</div>
		<div class="grid grid-cols-3 gap-3">
			<div><Label>To</Label><Input bind:value={to} /></div>
			<div><Label>Subject</Label><Input bind:value={subject} /></div>
			<div><Label>Text</Label><Input bind:value={text} /></div>
		</div>
		<Button onclick={() => sendMut.mutate()} disabled={sendMut.isPending || !to}>Send</Button>
	</Card>

	<Card class="p-4 space-y-3">
		<div class="font-medium">Email messages</div>
		<ResourceTable columns={msgCols} rows={messagesQuery.data?.items ?? []} emptyText="No messages yet." />
	</Card>

	<Card class="p-4 space-y-3">
		<div class="font-medium">Suppressed addresses (whole organization)</div>
		<div class="flex gap-2 items-end">
			<div><Label>Email</Label><Input bind:value={suppressEmail} /></div>
			<Button onclick={() => addSuppressionMut.mutate()} disabled={addSuppressionMut.isPending || !suppressEmail}>Add</Button>
		</div>
		<ResourceTable columns={suppressionCols} rows={suppressionsQuery.data?.items ?? []} emptyText="No suppressed addresses.">
			{#snippet actions(row: EmailSuppression)}
				<Button variant="outline" onclick={() => { removingId = row.id; removeSuppressionMut.mutate(); }}>Remove</Button>
			{/snippet}
		</ResourceTable>
	</Card>

	<Card class="p-4 space-y-3">
		<div class="font-medium flex items-center gap-2"><Flag class="h-4 w-4" />Feature flags</div>
		<div class="grid grid-cols-4 gap-3">
			<div><Label>Key</Label><Input bind:value={flagKey} placeholder="my-flag" /></div>
			<div><Label>Environment</Label><Input bind:value={flagEnv} /></div>
			<div><Label>Kind</Label><Input bind:value={flagKind} placeholder="boolean or percentage" /></div>
			<div><Label>Percentage</Label><Input type="number" bind:value={flagPct} /></div>
		</div>
		<Button onclick={() => createFlagMut.mutate()} disabled={createFlagMut.isPending || !flagKey}>Create flag</Button>
		<ResourceTable columns={flagCols} rows={flagsQuery.data?.items ?? []} emptyText="No flags yet." />
	</Card>

	<Card class="p-4 space-y-3">
		<div class="font-medium flex items-center gap-2"><Key class="h-4 w-4" />KV keys</div>
		<ResourceTable columns={[{label:"Key", value:(r:any)=>r.key, class:"font-mono text-xs"},{label:"Value", value:(r:any)=>r.value},{label:"Expires", value:(r:any)=>r.expires_at ?? ""}]} rows={(kvQuery.data?.items ?? []).map((r:any) => ({...r, id: r.key}))} emptyText="No keys yet." />
	</Card>

	<Card class="p-4 space-y-3">
		<div class="font-medium">Blob objects</div>
		<ResourceTable columns={[{label:"Key", value:(r:any)=>r.key, class:"font-mono text-xs"},{label:"Type", value:(r:any)=>r.content_type},{label:"Size", value:(r:any)=>r.size_bytes}]} rows={(blobQuery.data?.items ?? []).map((r:any) => ({...r, id: r.key}))} emptyText="No objects yet." />
	</Card>
</div>
