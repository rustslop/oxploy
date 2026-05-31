<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/advanced/security/show-security.tsx

  Security credentials configuration panel for an application.
  Visual parity: matches Dokploy's ShowSecurity component exactly —
  same Card layout, same empty state with LockKeyhole icon, same credential
  list items showing username/password in a bordered row with disabled inputs,
  same edit and delete action buttons, same Tailwind classes.

  Props:
    applicationId — the application whose security credentials are displayed
-->

<script lang="ts">
	import { toast } from "svelte-sonner";
	import Clipboard from "@lucide/svelte/icons/clipboard";
	import LockKeyhole from "@lucide/svelte/icons/lock-keyhole";
	import Trash2 from "@lucide/svelte/icons/trash-2";
	import { Button } from "$lib/components/ui/button";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import ConfirmDialog from "$lib/components/shared/ConfirmDialog.svelte";
	import SecurityForm from "./SecurityForm.svelte";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { securityApi, type SecurityCredential } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export interface SecurityHeadersProps {
		/** Application ID */
		applicationId: string;
	}

	let { applicationId }: SecurityHeadersProps = $props();

	// ── Queries ──────────────────────────────────────────────────────────

	const { data, refetch } = useQuery<SecurityCredential[]>(
		() => securityApi.list(applicationId),
		30000,
	);

	// ── Mutations ────────────────────────────────────────────────────────

	const deleteMutation = useMutation<string, Response>(
		(securityId) => securityApi.delete(securityId),
	);

	// ── Derived ──────────────────────────────────────────────────────────

	let credentials = $derived(data ?? []);
	let hasCredentials = $derived(credentials.length > 0);

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleCopy(value: string) {
		try {
			await navigator.clipboard.writeText(value);
			toast.success("Value is copied to clipboard");
		} catch {
			toast.error("Failed to copy to clipboard");
		}
	}

	async function handleDelete(securityId: string) {
		try {
			await deleteMutation.mutate(securityId);
			toast.success("Security deleted successfully");
			await refetch();
		} catch {
			toast.error("Error deleting security");
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's ShowSecurity component exactly.
  Card with "Security" header + description, add button in header when
  credentials exist, empty state with LockKeyhole icon when none exist,
  bordered rows with grid of username/password + copy/edit/delete actions.
-->
<Card class="bg-background">
	<CardHeader class="flex flex-row justify-between flex-wrap gap-4">
		<div>
			<CardTitle class="text-xl">Security</CardTitle>
			<CardDescription>Add basic auth to your application</CardDescription>
		</div>

		{#if hasCredentials}
			<SecurityForm {applicationId} onsaved={refetch}>
				Add Security
			</SecurityForm>
		{/if}
	</CardHeader>
	<CardContent class="flex flex-col gap-4">
		{#if !hasCredentials}
			<!--
			  Visual parity: matches Dokploy's empty state exactly —
			  same centered layout, same LockKeyhole icon at size-8, same text.
			-->
			<div class="flex w-full flex-col items-center justify-center gap-3 pt-10">
				<LockKeyhole class="size-8 text-muted-foreground" />
				<span class="text-base text-muted-foreground">
					No security configured
				</span>
				<SecurityForm {applicationId} onsaved={refetch}>
					Add Security
				</SecurityForm>
			</div>
		{:else}
			<!--
			  Visual parity: matches Dokploy's security list exactly —
			  same flex-col gap-6 layout, same bordered rounded-lg p-4 rows,
			  same grid grid-cols-1 md:grid-cols-2 for username/password fields,
			  same edit (ghost/hover:blue) + delete (ghost/hover:red) buttons.
			-->
			<div class="flex flex-col pt-2">
				<div class="flex flex-col gap-6">
					{#each credentials as credential (credential.securityId)}
						<div>
							<div class="flex w-full flex-col md:flex-row justify-between md:items-center gap-4 md:gap-10 border rounded-lg p-4">
								<div class="grid grid-cols-1 md:grid-cols-2 flex-col gap-4 md:gap-8">
									<!-- Username -->
									<div class="flex flex-col gap-2">
										<Label>Username</Label>
										<Input disabled value={credential.username} />
									</div>
									<!-- Password (hidden, with copy button) -->
									<div class="flex flex-col gap-2">
										<Label>Password</Label>
										<div class="flex w-full items-center space-x-2">
											<Input disabled type="password" value={credential.password} />
											<Button
												variant="secondary"
												onclick={() => handleCopy(credential.password)}
											>
												<Clipboard class="size-4 text-muted-foreground" />
											</Button>
										</div>
									</div>
								</div>
								<div class="flex flex-row gap-2">
									<SecurityForm
										{applicationId}
										securityId={credential.securityId}
										onsaved={refetch}
									/>

									<ConfirmDialog
										title="Delete Security"
										description="Are you sure you want to delete this security?"
										variant="destructive"
										confirmLabel="Delete"
										onconfirm={() => handleDelete(credential.securityId)}
									>
										<Button
											variant="ghost"
											size="icon"
											class="group hover:bg-red-500/10"
											disabled={deleteMutation.isPending}
										>
											<Trash2 class="size-4 text-primary group-hover:text-red-500" />
										</Button>
									</ConfirmDialog>
								</div>
							</div>
						</div>
					{/each}
				</div>
			</div>
		{/if}
	</CardContent>
</Card>
