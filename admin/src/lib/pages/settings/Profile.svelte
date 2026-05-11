<script lang="ts">
	import { createQuery, createMutation as useMutation, useQueryClient } from "@tanstack/svelte-query";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Separator } from "$lib/components/ui/separator";
	import { usersApi } from "$lib/api/client";

	let firstName = $state("");
	let lastName = $state("");
	let email = $state("");
	let currentPassword = $state("");
	let newPassword = $state("");
	let confirmPassword = $state("");
	const queryClient = useQueryClient();

	const user = createQuery(() => ({
		queryKey: ["user", "me"],
		queryFn: () => usersApi.me(),
	}));

	$effect(() => {
		if (user.data) {
			firstName = user.data.firstName ?? "";
			lastName = user.data.lastName ?? "";
			email = user.data.email ?? "";
		}
	});

	const updateMut = createMutation(() => ({
		mutationFn: (body: { firstName?: string; lastName?: string; email?: string }) =>
			usersApi.updateProfile(body),
		onSuccess: () => {
			queryClient.invalidateQueries({ queryKey: ["user", "me"] });
		},
	}));

	function handleSave() {
		updateMut.mutate({
			firstName: firstName.trim(),
			lastName: lastName.trim(),
			email: email.trim(),
		});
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
						<Button variant="outline" class="w-fit" disabled={!newPassword || newPassword !== confirmPassword}>
							Update password
						</Button>
					</div>

					{#if user.data?.twoFactorEnabled}
						<Separator />
						<div class="flex flex-col gap-3">
							<h2 class="text-sm font-semibold">Two-Factor Authentication</h2>
							<p class="text-xs text-muted-foreground">
								2FA is currently enabled on your account.
							</p>
							<Button variant="outline" class="w-fit text-red-600">
								Disable 2FA
							</Button>
						</div>
					{/if}
				</div>
			{/if}
		</div>
	</Card>
</div>
