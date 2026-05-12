<script lang="ts">
	import { createMutation, useQueryClient } from "@tanstack/svelte-query";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Separator } from "$lib/components/ui/separator";
	import { usersApi, authApi } from "$lib/api/client";

	let firstName = $state("");
	let lastName = $state("");
	let email = $state("");
	let currentPassword = $state("");
	let newPassword = $state("");
	let confirmPassword = $state("");
	let showDisable2FA = $state(false);
	let disable2FAPassword = $state("");
	const queryClient = useQueryClient();

	const user = useQuery(() => usersApi.me());

	$effect(() => {
		if (user.data) {
			firstName = user.data.first_name ?? "";
			lastName = user.data.last_name ?? "";
			email = user.data.email ?? "";
		}
	});

	const updateMut = createMutation(() => ({
		mutationFn: (body: { first_name?: string; last_name?: string; email?: string }) =>
			usersApi.updateProfile(body),
		onSuccess: () => {
			queryClient.invalidateQueries({ queryKey: ["user", "me"] });
		},
	}));

	const passwordMut = createMutation(() => ({
		mutationFn: (body: { current_password: string; new_password: string }) =>
			usersApi.changePassword(body),
		onSuccess: () => {
			currentPassword = "";
			newPassword = "";
			confirmPassword = "";
		},
	}));

	const disable2FAMut = createMutation(() => ({
		mutationFn: (body: { password: string }) => authApi.disable2FA(body),
		onSuccess: () => {
			queryClient.invalidateQueries({ queryKey: ["user", "me"] });
			showDisable2FA = false;
			disable2FAPassword = "";
		},
	}));

	function handleSave() {
		updateMut.mutate({
			first_name: firstName.trim(),
			last_name: lastName.trim(),
			email: email.trim(),
		});
	}

	function handleChangePassword() {
		if (!newPassword || newPassword !== confirmPassword || !currentPassword) return;
		passwordMut.mutate({
			current_password: currentPassword,
			new_password: newPassword,
		});
	}

	function handleDisable2FA() {
		if (!disable2FAPassword) return;
		disable2FAMut.mutate({ password: disable2FAPassword });
	}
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
					<div class="flex flex-col gap-4">
						<h2 class="text-sm font-semibold">Personal Information</h2>
						<div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
							<div class="flex flex-col gap-2">
								<Label for="firstName">First name</Label>
								<Input id="firstName" bind:value={firstName} placeholder="John" />
							</div>
							<div class="flex flex-col gap-2">
								<Label for="lastName">Last name</Label>
								<Input id="lastName" bind:value={lastName} placeholder="Doe" />
							</div>
						</div>
						<div class="flex flex-col gap-2">
							<Label for="email">Email</Label>
							<Input id="email" type="email" bind:value={email} placeholder="john@example.com" />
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
						</div>
					</div>

					<Separator />

					<div class="flex flex-col gap-4">
						<h2 class="text-sm font-semibold">Change Password</h2>
						<div class="flex flex-col gap-3 max-w-sm">
							<div class="flex flex-col gap-2">
								<Label for="currentPw">Current password</Label>
								<Input id="currentPw" type="password" bind:value={currentPassword} />
							</div>
							<div class="flex flex-col gap-2">
								<Label for="newPw">New password</Label>
								<Input id="newPw" type="password" bind:value={newPassword} />
							</div>
							<div class="flex flex-col gap-2">
								<Label for="confirmPw">Confirm password</Label>
								<Input id="confirmPw" type="password" bind:value={confirmPassword} />
							</div>
						</div>
						{#if passwordMut.isError}
							<p class="text-xs text-red-500">{passwordMut.error?.message ?? "Failed to change password"}</p>
						{/if}
						{#if passwordMut.isSuccess}
							<span class="text-xs text-emerald-600">Password updated</span>
						{/if}
						<div class="flex items-center gap-2">
							<Button variant="outline" class="w-fit" disabled={!newPassword || newPassword !== confirmPassword || !currentPassword || passwordMut.isPending} onclick={handleChangePassword}>
								{passwordMut.isPending ? "Updating..." : "Update password"}
							</Button>
						</div>
					</div>

					{#if user.data?.two_factor_enabled}
						<Separator />
						<div class="flex flex-col gap-3">
							<h2 class="text-sm font-semibold">Two-Factor Authentication</h2>
							<p class="text-xs text-muted-foreground">
								2FA is currently enabled on your account.
							</p>
							{#if showDisable2FA}
								<div class="flex flex-col gap-3 max-w-sm rounded-lg border p-4">
									<p class="text-sm">Enter your password to disable 2FA:</p>
									<Input type="password" bind:value={disable2FAPassword} placeholder="Password" />
									{#if disable2FAMut.isError}
										<p class="text-xs text-red-500">{disable2FAMut.error?.message ?? "Failed to disable 2FA"}</p>
									{/if}
									<div class="flex items-center gap-2">
										<Button variant="destructive" onclick={handleDisable2FA} disabled={!disable2FAPassword || disable2FAMut.isPending}>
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
