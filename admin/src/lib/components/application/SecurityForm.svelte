<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/advanced/security/handle-security.tsx

  Dialog form for creating or editing a basic auth security credential.
  Visual parity: matches Dokploy's HandleSecurity component exactly — same Dialog
  layout with trigger button (icon for edit, label for create), same form fields
  (Username input, Password input with type="password"), same Tailwind classes.

  Props:
    applicationId — the application ID
    securityId   — optional; when provided the form is in edit mode
    open         — bindable open state for the dialog
    onsaved      — callback after successful create/update
    children     — optional trigger content (defaults to Plus icon for create mode)
-->

<script lang="ts">
	import { toast } from "svelte-sonner";
	import PenBoxIcon from "@lucide/svelte/icons/pen-box";
	import Plus from "@lucide/svelte/icons/plus";
	import type { Snippet } from "svelte";
	import { Button } from "$lib/components/ui/button";
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
		DialogTrigger,
	} from "$lib/components/ui/dialog";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import Spinner from "$lib/components/shared/Spinner.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import {
		securityApi,
		type CreateSecurityBody,
		type UpdateSecurityBody,
		type SecurityCredential,
	} from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export interface SecurityFormProps {
		/** Application ID */
		applicationId: string;
		/** Security ID — when provided, form is in edit mode */
		securityId?: string;
		/** Bindable open state */
		open?: boolean;
		/** Callback after successful create/update */
		onsaved?: () => void;
		/** Trigger element */
		children?: Snippet;
	}

	let {
		applicationId,
		securityId,
		open = $bindable(false),
		onsaved,
		children,
	}: SecurityFormProps = $props();

	let isEditMode = $derived(!!securityId);

	// ── State ────────────────────────────────────────────────────────────

	let username = $state("");
	let password = $state("");
	let usernameError = $state<string | null>(null);
	let passwordError = $state<string | null>(null);

	// ── Mutations ────────────────────────────────────────────────────────

	const createMutation = useMutation<CreateSecurityBody, SecurityCredential>(
		(vars) => securityApi.create(vars),
		{
			onSuccess: () => {
				toast.success("Security Created");
				open = false;
				onsaved?.();
			},
			onError: () => {
				toast.error("Error creating security");
			},
		},
	);

	const updateMutation = useMutation<UpdateSecurityBody, SecurityCredential>(
		(vars) => securityApi.update(vars),
		{
			onSuccess: () => {
				toast.success("Security Updated");
				open = false;
				onsaved?.();
			},
			onError: () => {
				toast.error("Error updating the security");
			},
		},
	);

	let activeMutation = $derived(isEditMode ? updateMutation : createMutation);

	// ── Effects ──────────────────────────────────────────────────────────

	// Load security data when editing and dialog opens
	$effect(() => {
		if (open && securityId) {
			securityApi.one(securityId).then((data: SecurityCredential) => {
				username = data.username;
				password = data.password;
				usernameError = null;
				passwordError = null;
			}).catch(() => {
				toast.error("Error loading security data");
			});
		} else if (open && !securityId) {
			// Reset form for create mode
			username = "";
			password = "";
			usernameError = null;
			passwordError = null;
		}
	});

	// ── Validation ───────────────────────────────────────────────────────

	function validate(): boolean {
		usernameError = !username.trim() ? "Username is required" : null;
		passwordError = !password.trim() ? "Password is required" : null;
		return !usernameError && !passwordError;
	}

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleSubmit(e: SubmitEvent) {
		e.preventDefault();
		if (!validate()) return;

		if (isEditMode && securityId) {
			await updateMutation.mutate({
				securityId,
				username,
				password,
			});
		} else {
			await createMutation.mutate({
				applicationId,
				username,
				password,
			});
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's HandleSecurity component exactly.
  Dialog trigger: icon button (PenBoxIcon) for edit mode, Button with children
  for create mode. Dialog content: "Security" title, description with
  "Update"/"Add" text, form fields in grid gap-4 layout, Create/Update button.
-->
<Dialog bind:open>
	<DialogTrigger>
		{#if isEditMode}
			<Button
				variant="ghost"
				size="icon"
				class="group hover:bg-blue-500/10"
			>
				<PenBoxIcon class="size-3.5 text-primary group-hover:text-blue-500" />
			</Button>
		{:else if children}
			<Button>
				{@render children()}
			</Button>
		{:else}
			<Button>
				<Plus class="h-4 w-4" />
			</Button>
		{/if}
	</DialogTrigger>
	<DialogContent class="sm:max-w-lg">
		<DialogHeader>
			<DialogTitle>Security</DialogTitle>
			<DialogDescription>
				{isEditMode ? "Update" : "Add"} security to your application
			</DialogDescription>
		</DialogHeader>

		{#if activeMutation.isError && activeMutation.error}
			<AlertBlock type="error">{activeMutation.error}</AlertBlock>
		{/if}

		<form
			id="hook-form-add-security"
			onsubmit={handleSubmit}
			class="grid w-full gap-4"
		>
			<div class="flex flex-col gap-4">
				<!-- Username -->
				<div class="flex flex-col gap-2">
					<Label for="security-username">Username</Label>
					<Input
						id="security-username"
						placeholder="test1"
						bind:value={username}
						aria-invalid={!!usernameError || undefined}
					/>
					{#if usernameError}
						<p class="text-sm font-medium text-destructive">{usernameError}</p>
					{/if}
				</div>

				<!-- Password -->
				<div class="flex flex-col gap-2">
					<Label for="security-password">Password</Label>
					<Input
						id="security-password"
						placeholder="test"
						type="password"
						bind:value={password}
						aria-invalid={!!passwordError || undefined}
					/>
					{#if passwordError}
						<p class="text-sm font-medium text-destructive">{passwordError}</p>
					{/if}
				</div>
			</div>
		</form>

		<DialogFooter>
			<Button
				type="submit"
				form="hook-form-add-security"
				disabled={activeMutation.isPending}
			>
				{#if activeMutation.isPending}
					<Spinner size="sm" />
				{/if}
				{isEditMode ? "Update" : "Create"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
