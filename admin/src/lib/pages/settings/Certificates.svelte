<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Plus, Trash2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import SettingsForm from "$lib/components/shared/SettingsForm.svelte";
	import {
		Dialog,
		DialogClose,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
	} from "$lib/components/ui/dialog";
	import { certificatesApi, type Certificate } from "$lib/api/client";

	// The certificates uploaded by the user. Those Let's Encrypt issued are listed per server, on
	// the Proxy page. The key is written to the proxy and encrypted at rest; no answer sends it back.
	const certificates = useQuery(() => certificatesApi.list());

	const columns: Column<Certificate>[] = [
		{ label: "Name", value: (certificate) => certificate.name, class: "font-medium" },
		{ label: "File on the server", value: (certificate) => certificate.certificate_path, class: "font-mono text-xs" },
		{
			label: "Server",
			value: (certificate) => (certificate.server_id === null ? "This host" : certificate.server_id),
		},
		{
			label: "Auto renew",
			value: (certificate) => (certificate.auto_renew === null || certificate.auto_renew === undefined ? null : certificate.auto_renew ? "On" : "Off"),
		},
	];

	type Upload = { name: string; certificate_chain: string; private_key: string };
	const emptyUpload: Upload = { name: "", certificate_chain: "", private_key: "" };
	const uploadFields: Field<Upload>[] = [
		{ kind: "text", name: "name", label: "Name", required: true, placeholder: "example.com" },
		{
			kind: "code",
			name: "certificate_chain",
			label: "Certificate chain (PEM)",
			required: true,
			placeholder: "-----BEGIN CERTIFICATE-----",
		},
		{
			kind: "code",
			name: "private_key",
			label: "Private key (PEM)",
			required: true,
			placeholder: "-----BEGIN PRIVATE KEY-----",
		},
	];

	let showUpload = $state(false);
	let upload = $state<Upload>({ ...emptyUpload });
	const uploadMut = useMutation(
		(_v: void) =>
			certificatesApi.upload({
				name: upload.name.trim(),
				certificate_chain: upload.certificate_chain.trim(),
				private_key: upload.private_key.trim(),
				organization_id: "default",
			}),
		{
			onSuccess: () => {
				void certificates.refetch();
				upload = { ...emptyUpload };
				showUpload = false;
			},
		},
	);

	let deleting = $state<Certificate | null>(null);
	const deleteMut = useMutation(
		(certificate: Certificate) => certificatesApi.delete(certificate.id),
		{
			onSuccess: () => {
				deleting = null;
				void certificates.refetch();
			},
		},
	);

	// A certificate is replaced, or renamed (DOM-005). The chain and the key go together, or neither.
	type Replace = { name: string; auto_renew: boolean; certificate_chain: string; private_key: string };
	const replaceFields: Field<Replace>[] = [
		{ kind: "text", name: "name", label: "Name", required: true },
		{ kind: "toggle", name: "auto_renew", label: "Auto renew" },
		{
			kind: "code",
			name: "certificate_chain",
			label: "New certificate chain (PEM)",
			help: "Leave both empty to keep the certificate and change the name or the renewal alone.",
		},
		{ kind: "code", name: "private_key", label: "New private key (PEM)" },
	];
	let editing = $state<{ id: string; certificate: Certificate } | null>(null);
	function readReplace(resource: { id: string; certificate: Certificate }): Replace {
		return {
			name: resource.certificate.name,
			auto_renew: resource.certificate.auto_renew === true,
			certificate_chain: "",
			private_key: "",
		};
	}
	function writeReplace(values: Replace): Promise<{ id: string; certificate: Certificate }> {
		if (!editing) return Promise.reject(new Error("No certificate is open."));
		const replacing = values.certificate_chain.trim() !== "" || values.private_key.trim() !== "";
		const renewChanged = editing.certificate.auto_renew === true !== values.auto_renew;
		return certificatesApi
			.update(editing.id, {
				name: values.name.trim(),
				...(renewChanged ? { auto_renew: values.auto_renew } : {}),
				...(replacing
					? { certificate_chain: values.certificate_chain.trim(), private_key: values.private_key.trim() }
					: {}),
			})
			.then((certificate) => ({ id: certificate.id, certificate }));
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<div>
					<h1 class="text-2xl font-semibold tracking-tight">Certificates</h1>
					<p class="text-sm text-muted-foreground">
						Certificates you uploaded. A domain names one to be served with it; those Let's Encrypt issued are on the Proxy page.
					</p>
				</div>
				<Button onclick={() => (showUpload = !showUpload)}>
					<Plus class="size-4" />
					Upload Certificate
				</Button>
			</div>

			{#if showUpload}
				<ResourceForm
					class="max-w-xl border rounded-lg p-4"
					fields={uploadFields}
					bind:values={upload}
					title="Upload a custom certificate"
					description="The chain and the private key are written to the proxy; the key is encrypted at rest and never shown again."
					submitLabel="Upload"
					pendingLabel="Uploading…"
					pending={uploadMut.isPending}
					error={uploadMut.error}
					fieldErrors={uploadMut.fields}
					onsubmit={() => uploadMut.mutate()}
				/>
			{/if}

			{#if editing}
				<div class="max-w-xl border rounded-lg p-4">
					<SettingsForm
						title="Replace {editing.certificate.name}"
						description="A new chain and key replace the files on the server, and the proxy serves them from then on."
						fields={replaceFields}
						resource={editing}
						read={readReplace}
						write={writeReplace}
						onSaved={(stored) => {
							editing = stored;
							void certificates.refetch();
						}}
					/>
					<Button variant="outline" size="sm" onclick={() => (editing = null)}>Close</Button>
				</div>
			{/if}

			<ResourceTable
				{columns}
				rows={certificates.data}
				loading={certificates.isLoading}
				error={certificates.error}
				emptyText="No certificates uploaded"
				onRetry={() => certificates.refetch()}
			>
				{#snippet actions(certificate)}
					<Button variant="ghost" size="sm" onclick={() => (editing = { id: certificate.id, certificate })}>
						Replace
					</Button>
					<Button
						variant="ghost"
						size="sm"
						class="text-destructive hover:text-destructive"
						onclick={() => (deleting = certificate)}
						aria-label="Delete {certificate.name}"
					>
						<Trash2 class="size-4" />
						Delete
					</Button>
				{/snippet}
			</ResourceTable>
		</div>
	</Card>
</div>

<Dialog open={deleting !== null} onOpenChange={(open) => { if (!open) deleting = null; }}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Delete Certificate</DialogTitle>
			<DialogDescription>
				Are you sure you want to remove "{deleting?.name}"? Domains served with it lose their certificate.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button
				variant="destructive"
				disabled={deleteMut.isPending}
				onclick={() => deleting && deleteMut.mutate(deleting)}
			>
				{deleteMut.isPending ? "Deleting…" : "Delete"}
			</Button>
			{#if deleteMut.error}
				<p role="alert" class="text-sm text-destructive">{deleteMut.error}</p>
			{/if}
		</DialogFooter>
	</DialogContent>
</Dialog>
