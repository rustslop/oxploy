<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Pencil, Plus, Trash2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import { authApi, passkeysApi } from "$lib/api/client";
	import type { Schema } from "$lib/api/generated";
	import { creationOptions, registered } from "$lib/webauthn";

	// The passkeys of the signed-in user (IAM-021): register one with the browser, then list,
	// rename and remove them.
	type Passkey = Schema<"PasskeyResponse">;

	let { showTitle = true }: { showTitle?: boolean } = $props();

	const passkeys = useQuery(() => passkeysApi.list());

	const columns: Column<Passkey>[] = [
		{ label: "Name", value: (passkey) => passkey.name, class: "font-medium" },
		{ label: "Device", value: (passkey) => passkey.device_type },
		{ label: "Synced", value: (passkey) => (passkey.backed_up ? "Yes, to the account of the device" : "No: this device alone") },
		{ label: "Added", value: (passkey) => passkey.created_at },
	];

	type NameValues = { name: string };
	const nameFields: Field<NameValues>[] = [
		{ kind: "text", name: "name", label: "Name", required: true, placeholder: "YubiKey 5, phone" },
	];

	let showAdd = $state(false);
	let adding = $state(false);
	let addError = $state("");
	let name = $state<NameValues>({ name: "" });

	// The browser asks for the passkey; the API is then given what it answered.
	async function add() {
		addError = "";
		adding = true;
		try {
			const started = await authApi.passkeyRegisterStart();
			const credential = await navigator.credentials.create({
				publicKey: creationOptions(started.options.publicKey),
			});
			if (!credential) throw new Error("No passkey was created");
			await authApi.passkeyRegisterFinish({
				challenge_id: started.challenge_id,
				name: name.name.trim(),
				credential: registered(credential as PublicKeyCredential),
			});
			name = { name: "" };
			showAdd = false;
			passkeys.refetch();
		} catch (e) {
			addError = e instanceof Error ? e.message : String(e);
		} finally {
			adding = false;
		}
	}

	let renaming = $state<Passkey | null>(null);
	let newName = $state<NameValues>({ name: "" });

	const renameMut = useMutation(
		() => passkeysApi.rename(renaming!.id, newName.name.trim()),
		{
			onSuccess: () => {
				renaming = null;
				passkeys.refetch();
			},
		},
	);

	const removeMut = useMutation(
		(id: string) => passkeysApi.remove(id),
		{ onSuccess: () => passkeys.refetch() },
	);
</script>

{#if showTitle}
	<h2 class="text-base font-semibold">Passkeys</h2>
	<p class="text-sm text-muted-foreground">
		Sign in with a passkey kept by your device or password manager instead of a password.
	</p>
{/if}

{#if showAdd}
	<div class="flex flex-col gap-3 rounded-lg border p-4 max-w-md">
		<ResourceForm
			fields={nameFields}
			bind:values={name}
			title="Add a passkey"
			description="The browser or the device asks for the passkey, a fingerprint or a security key."
			submitLabel="Continue"
			pendingLabel="Waiting for the passkey…"
			pending={adding}
			error={addError}
			onsubmit={add}
			oncancel={() => { showAdd = false; addError = ""; }}
		/>
	</div>
{:else if renaming}
	<div class="flex flex-col gap-3 rounded-lg border p-4 max-w-md">
		<ResourceForm
			fields={nameFields}
			bind:values={newName}
			title="Rename {renaming.name ?? 'passkey'}"
			submitLabel="Save"
			pending={renameMut.isPending}
			error={renameMut.error}
			fieldErrors={renameMut.fields}
			onsubmit={() => renameMut.mutate()}
			oncancel={() => renaming = null}
		/>
	</div>
{:else}
	<div>
		<Button size="sm" onclick={() => (showAdd = true)} disabled={!passkeys.data}>
			<Plus class="size-4" />
			Add a passkey
		</Button>
	</div>
{/if}

{#if removeMut.error}
	<p role="alert" class="text-sm text-destructive">{removeMut.error}</p>
{/if}

<ResourceTable
	{columns}
	rows={passkeys.data}
	loading={passkeys.isLoading}
	error={passkeys.error}
	emptyText="No passkey yet."
	onRetry={() => passkeys.refetch()}
>
	{#snippet actions(passkey)}
		<Button variant="ghost" size="sm" onclick={() => { newName = { name: passkey.name ?? "" }; renaming = passkey; }} aria-label="Rename {passkey.name ?? 'passkey'}" title="Rename">
			<Pencil class="size-4" />
		</Button>
		<Button variant="ghost" size="sm" disabled={removeMut.isPending} onclick={() => removeMut.mutate(passkey.id)} aria-label="Remove {passkey.name ?? 'passkey'}" title="Remove">
			<Trash2 class="size-4 text-destructive" />
		</Button>
	{/snippet}
</ResourceTable>
