<script lang="ts">
	import { z } from "zod";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Separator } from "$lib/components/ui/separator";
	import Passkeys from "$lib/components/shared/Passkeys.svelte";
	import SsoLink from "$lib/components/shared/SsoLink.svelte";
	import { accountDeletionApi, usersApi, authApi } from "$lib/api/client";
	import TypedConfirm from "$lib/components/shared/TypedConfirm.svelte";

	// ---------------------------------------------------------------------------
	// Validation schemas
	// ---------------------------------------------------------------------------

	const profileSchema = z.object({
		firstName: z.string().min(1, "First name is required"),
		lastName: z.string().min(1, "Last name is required"),
		email: z.string().min(1, "Email is required").email("Email must be a valid email"),
	});

	type ProfileValues = z.infer<typeof profileSchema>;

	const passwordBaseSchema = z.object({
		currentPassword: z.string().min(1, "Current password is required"),
		newPassword: z.string().min(8, "Password must be at least 8 characters"),
		confirmPassword: z.string().min(1, "Please confirm your new password"),
	});

	const passwordSchema = passwordBaseSchema.refine(
		(data) => data.newPassword === data.confirmPassword,
		{
			message: "Passwords do not match",
			path: ["confirmPassword"],
		},
	);

	type PasswordValues = z.infer<typeof passwordBaseSchema>;

	const disable2FASchema = z.object({
		disable2FAPassword: z.string().min(1, "Password is required to disable 2FA"),
	});

	type Disable2FAValues = z.infer<typeof disable2FASchema>;

	// ---------------------------------------------------------------------------
	// State
	// ---------------------------------------------------------------------------

	let firstName = $state("");
	let lastName = $state("");
	let email = $state("");
	let currentPassword = $state("");
	let newPassword = $state("");
	let confirmPassword = $state("");
	let showDisable2FA = $state(false);
	let disable2FAPassword = $state("");

	let profileErrors = $state<Partial<Record<keyof ProfileValues, string>>>({});
	let profileTouched = $state<Partial<Record<keyof ProfileValues, boolean>>>({});
	let passwordErrors = $state<Partial<Record<keyof PasswordValues, string>>>({});
	let passwordTouched = $state<Partial<Record<keyof PasswordValues, boolean>>>({});
	let disable2FAErrors = $state<Partial<Record<keyof Disable2FAValues, string>>>({});
	let disable2FATouched = $state<Partial<Record<keyof Disable2FAValues, boolean>>>({});

	const user = useQuery(() => usersApi.me());

	$effect(() => {
		if (user.data) {
			firstName = user.data.first_name ?? "";
			lastName = user.data.last_name ?? "";
			email = user.data.email ?? "";
		}
	});

	// ---------------------------------------------------------------------------
	// Derived
	// ---------------------------------------------------------------------------

	const profileFormValues = $derived<ProfileValues>({ firstName, lastName, email });
	const passwordFormValues = $derived<PasswordValues>({ currentPassword, newPassword, confirmPassword });
	const disable2FAFormValues = $derived<Disable2FAValues>({ disable2FAPassword });

	const isPasswordFormValid = $derived(passwordSchema.safeParse(passwordFormValues).success);

	const isDisable2FAValid = $derived(disable2FASchema.safeParse(disable2FAFormValues).success);

	// ---------------------------------------------------------------------------
	// Validation helpers
	// ---------------------------------------------------------------------------

	function validateProfileField(field: keyof ProfileValues): string | undefined {
		const result = profileSchema.shape[field].safeParse(profileFormValues[field]);
		if (!result.success) return result.error.issues[0].message;
		return undefined;
	}

	function validatePasswordField(field: keyof PasswordValues): string | undefined {
		if (field === "confirmPassword") {
			const result = passwordSchema.safeParse(passwordFormValues);
			if (!result.success) {
				const match = result.error.issues.find((i) => i.path[0] === field);
				if (match) return match.message;
			}
			return undefined;
		}
		const result = passwordBaseSchema.shape[field].safeParse(passwordFormValues[field]);
		if (!result.success) return result.error.issues[0].message;
		return undefined;
	}

	// ---------------------------------------------------------------------------
	// Mutations
	// ---------------------------------------------------------------------------

	const updateMut = useMutation(
		(body: { first_name?: string; last_name?: string; email?: string }) =>
			usersApi.updateProfile(body),
		{ onSuccess: () => user.refetch() },
	);

	const passwordMut = useMutation(
		(body: { current_password: string; new_password: string }) =>
			usersApi.changePassword(body),
		{
			onSuccess: () => {
				currentPassword = "";
				newPassword = "";
				confirmPassword = "";
				passwordErrors = {};
				passwordTouched = {};
			},
		},
	);

	const disable2FAMut = useMutation(
		(body: { password: string }) => authApi.disable2FA(body),
		{
			onSuccess: () => {
				user.refetch();
				showDisable2FA = false;
				disable2FAPassword = "";
				disable2FAErrors = {};
				disable2FATouched = {};
			},
		},
	);

	// ---------------------------------------------------------------------------
	// Submit handlers
	// ---------------------------------------------------------------------------

	function handleSave() {
		const result = profileSchema.safeParse(profileFormValues);
		if (!result.success) {
			const fieldErrors: Partial<Record<keyof ProfileValues, string>> = {};
			for (const issue of result.error.issues) {
				const field = issue.path[0] as keyof ProfileValues;
				if (!fieldErrors[field]) fieldErrors[field] = issue.message;
			}
			profileErrors = fieldErrors;
			profileTouched = { firstName: true, lastName: true, email: true };
			return;
		}
		profileErrors = {};
		updateMut.mutate({
			first_name: firstName.trim(),
			last_name: lastName.trim(),
			email: email.trim(),
		});
	}

	function handleChangePassword() {
		const result = passwordSchema.safeParse(passwordFormValues);
		if (!result.success) {
			const fieldErrors: Partial<Record<keyof PasswordValues, string>> = {};
			for (const issue of result.error.issues) {
				const field = issue.path[0] as keyof PasswordValues;
				if (!fieldErrors[field]) fieldErrors[field] = issue.message;
			}
			passwordErrors = fieldErrors;
			passwordTouched = { currentPassword: true, newPassword: true, confirmPassword: true };
			return;
		}
		passwordErrors = {};
		passwordMut.mutate({
			current_password: currentPassword,
			new_password: newPassword,
		});
	}

	function handleDisable2FA() {
		const result = disable2FASchema.safeParse(disable2FAFormValues);
		if (!result.success) {
			const fieldErrors: Partial<Record<keyof Disable2FAValues, string>> = {};
			for (const issue of result.error.issues) {
				const field = issue.path[0] as keyof Disable2FAValues;
				if (!fieldErrors[field]) fieldErrors[field] = issue.message;
			}
			disable2FAErrors = fieldErrors;
			disable2FATouched = { disable2FAPassword: true };
			return;
		}
		disable2FAErrors = {};
		disable2FAMut.mutate({ password: disable2FAPassword });
	}

	// ── Delete my account (IAM-022, P17.S24) ─────────────────────────────

	let deletionCheck = $state<{ can_delete: boolean; blockers: Array<{ organization_id: string; organization_name: string; reason: string }> } | null>(null);
	const deletionCheckMut = useMutation(() => accountDeletionApi.check(), { onSuccess: (r) => (deletionCheck = r) });
	let requestCodeMessage = $state<string | null>(null);
	const requestCodeMut = useMutation(() => accountDeletionApi.requestCode(), { onSuccess: (r) => (requestCodeMessage = r.message) });
	let deleteCode = $state("");
	let confirmDeleteAccount = $state(false);
	const deleteAccountMut = useMutation((code: string) => accountDeletionApi.deleteAccount(code), {
		onSuccess: () => {
			window.location.href = "/";
		},
	});
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<h1 class="text-2xl font-semibold tracking-tight">Profile</h1>

			{#if user.isLoading}
				<div class="animate-pulse flex flex-col gap-4">
					{#each Array(3) as _}
						<div class="h-10 bg-muted rounded"></div>
					{/each}
				</div>
			{:else}
				<div class="flex flex-col gap-6 max-w-2xl">
					<!-- Personal Information -->
					<div class="flex flex-col gap-4">
						<h2 class="text-sm font-semibold">Personal Information</h2>
						<div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
							<div class="flex flex-col gap-2">
								<Label for="firstName">First name</Label>
								<Input id="firstName" bind:value={firstName} placeholder="John"
									onblur={() => {
										profileTouched.firstName = true;
										profileErrors.firstName = validateProfileField("firstName");
									}}
								/>
								{#if profileTouched.firstName && profileErrors.firstName}
									<p class="text-xs text-destructive">{profileErrors.firstName}</p>
								{/if}
							</div>
							<div class="flex flex-col gap-2">
								<Label for="lastName">Last name</Label>
								<Input id="lastName" bind:value={lastName} placeholder="Doe"
									onblur={() => {
										profileTouched.lastName = true;
										profileErrors.lastName = validateProfileField("lastName");
									}}
								/>
								{#if profileTouched.lastName && profileErrors.lastName}
									<p class="text-xs text-destructive">{profileErrors.lastName}</p>
								{/if}
							</div>
						</div>
						<div class="flex flex-col gap-2">
							<Label for="email">Email</Label>
							<Input id="email" type="email" bind:value={email} placeholder="john@example.com"
								onblur={() => {
									profileTouched.email = true;
									profileErrors.email = validateProfileField("email");
								}}
							/>
							{#if profileTouched.email && profileErrors.email}
								<p class="text-xs text-destructive">{profileErrors.email}</p>
							{/if}
						</div>
						<div class="flex items-center gap-2">
							<Button
								onclick={handleSave}
								disabled={updateMut.isPending}
							>
								{updateMut.isPending ? "Saving..." : "Save changes"}
							</Button>
							{#if updateMut.isSuccess}
								<span class="text-xs text-emerald-600">Saved</span>
							{/if}
							{#if updateMut.isError}
								<span class="text-xs text-red-500">{updateMut.error ?? "Failed to save"}</span>
							{/if}
						</div>
					</div>

					<Separator />

					<!-- Change Password -->
					<div class="flex flex-col gap-4">
						<h2 class="text-sm font-semibold">Change Password</h2>
						<div class="flex flex-col gap-3 max-w-sm">
							<div class="flex flex-col gap-2">
								<Label for="currentPw">Current password</Label>
								<Input id="currentPw" type="password" bind:value={currentPassword}
									onblur={() => {
										passwordTouched.currentPassword = true;
										passwordErrors.currentPassword = validatePasswordField("currentPassword");
									}}
								/>
								{#if passwordTouched.currentPassword && passwordErrors.currentPassword}
									<p class="text-xs text-destructive">{passwordErrors.currentPassword}</p>
								{/if}
							</div>
							<div class="flex flex-col gap-2">
								<Label for="newPw">New password</Label>
								<Input id="newPw" type="password" bind:value={newPassword}
									onblur={() => {
										passwordTouched.newPassword = true;
										passwordErrors.newPassword = validatePasswordField("newPassword");
									}}
								/>
								{#if passwordTouched.newPassword && passwordErrors.newPassword}
									<p class="text-xs text-destructive">{passwordErrors.newPassword}</p>
								{/if}
							</div>
							<div class="flex flex-col gap-2">
								<Label for="confirmPw">Confirm password</Label>
								<Input id="confirmPw" type="password" bind:value={confirmPassword}
									onblur={() => {
										passwordTouched.confirmPassword = true;
										passwordErrors.confirmPassword = validatePasswordField("confirmPassword");
									}}
								/>
								{#if passwordTouched.confirmPassword && passwordErrors.confirmPassword}
									<p class="text-xs text-destructive">{passwordErrors.confirmPassword}</p>
								{/if}
							</div>
						</div>
						{#if passwordMut.isError}
							<p class="text-xs text-red-500">{passwordMut.error ?? "Failed to change password"}</p>
						{/if}
						{#if passwordMut.isSuccess}
							<span class="text-xs text-emerald-600">Password updated</span>
						{/if}
						<div class="flex items-center gap-2">
							<Button variant="outline" class="w-fit" disabled={!isPasswordFormValid || passwordMut.isPending} onclick={handleChangePassword}>
								{passwordMut.isPending ? "Updating..." : "Update password"}
							</Button>
						</div>
					</div>

					<!-- Passkeys (IAM-021) -->
					<Separator />
					<div class="flex flex-col gap-3">
						<Passkeys />
					</div>

					<SsoLink />

					<Separator />
					<div class="flex flex-col gap-3">
						<h2 class="text-sm font-semibold">Delete my account</h2>
						<p class="text-xs text-muted-foreground">This ends your account, your sessions and your API keys. It cannot be undone.</p>
						{#if deletionCheck}
							{#if deletionCheck.can_delete}
								<p class="text-sm text-muted-foreground">You can delete your account: you are not the sole owner of any organization.</p>
							{:else}
								<p class="text-sm text-muted-foreground">You cannot delete your account yet:</p>
								<ul class="list-disc pl-5 text-sm text-muted-foreground">{#each deletionCheck.blockers as blocker (blocker.organization_id)}<li>{blocker.organization_name}: {blocker.reason}</li>{/each}</ul>
							{/if}
						{/if}
						{#if deletionCheckMut.error}<p role="alert" class="text-sm text-destructive">{deletionCheckMut.error}</p>{/if}
						<Button variant="outline" class="w-fit" disabled={deletionCheckMut.isPending} onclick={() => deletionCheckMut.mutate()}>{deletionCheckMut.isPending ? "Checking…" : "Check whether I can delete my account"}</Button>
						{#if deletionCheck?.can_delete}
							<Button variant="outline" class="w-fit" disabled={requestCodeMut.isPending} onclick={() => requestCodeMut.mutate()}>{requestCodeMut.isPending ? "Sending…" : "Email me a confirmation code"}</Button>
							{#if requestCodeMessage}<p role="status" class="text-sm text-muted-foreground">{requestCodeMessage}</p>{/if}
							{#if requestCodeMut.error}<p role="alert" class="text-sm text-destructive">{requestCodeMut.error}</p>{/if}
							<div class="flex flex-col gap-2 max-w-sm">
								<Label for="delete-code">Confirmation code from your email</Label>
								<Input id="delete-code" bind:value={deleteCode} placeholder="123456" />
							</div>
							<Button variant="destructive" class="w-fit" disabled={!deleteCode.trim()} onclick={() => (confirmDeleteAccount = true)}>Delete my account</Button>
						{/if}
					</div>

					<TypedConfirm
						open={confirmDeleteAccount}
						title="Delete your account?"
						description="Your account, sessions and API keys are deleted. This cannot be undone."
						expected={user.data?.email ?? ""}
						confirmLabel="Delete my account"
						pending={deleteAccountMut.isPending}
						error={deleteAccountMut.error}
						onconfirm={() => deleteAccountMut.mutate(deleteCode.trim())}
						onopenchange={(open) => (confirmDeleteAccount = open)}
					/>

					{#if user.data?.two_factor_enabled}
						<Separator />
						<!-- Two-Factor Authentication -->
						<div class="flex flex-col gap-3">
							<h2 class="text-sm font-semibold">Two-Factor Authentication</h2>
							<p class="text-xs text-muted-foreground">
								2FA is currently enabled on your account.
							</p>
							{#if showDisable2FA}
								<div class="flex flex-col gap-3 max-w-sm rounded-lg border p-4">
									<p class="text-sm">Enter your password to disable 2FA:</p>
									<div class="flex flex-col gap-2">
										<Input type="password" bind:value={disable2FAPassword} placeholder="Password"
											onblur={() => {
												disable2FATouched.disable2FAPassword = true;
												disable2FAErrors.disable2FAPassword = disable2FASchema.shape.disable2FAPassword.safeParse(disable2FAPassword).success
													? undefined
													: "Password is required to disable 2FA";
											}}
										/>
										{#if disable2FATouched.disable2FAPassword && disable2FAErrors.disable2FAPassword}
											<p class="text-xs text-destructive">{disable2FAErrors.disable2FAPassword}</p>
										{/if}
									</div>
									{#if disable2FAMut.isError}
										<p class="text-xs text-red-500">{disable2FAMut.error ?? "Failed to disable 2FA"}</p>
									{/if}
									<div class="flex items-center gap-2">
										<Button variant="destructive" onclick={handleDisable2FA} disabled={!isDisable2FAValid || disable2FAMut.isPending}>
											{disable2FAMut.isPending ? "Disabling..." : "Confirm Disable"}
										</Button>
										<Button variant="outline" onclick={() => { showDisable2FA = false; disable2FAPassword = ""; }}>Cancel</Button>
									</div>
								</div>
							{:else}
								<Button variant="outline" class="w-fit text-red-600" onclick={() => (showDisable2FA = true)}>
									Disable 2FA
								</Button>
							{/if}
						</div>
					{/if}
				</div>
			{/if}
		</div>
	</Card>
</div>
