<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import {
		Key,
		Loader2,
		ShieldCheck,
		CheckCircle2,
		XCircle,
		X,
	} from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import {
		Dialog,
		DialogContent,
		DialogHeader,
		DialogTitle,
		DialogDescription,
		DialogFooter,
		DialogClose,
	} from "$lib/components/ui/dialog";

	let licenseKey = $state("");
	let showActivateDialog = $state(false);
	let showDeactivateDialog = $state(false);
	let toast: { ok: boolean; message: string } | null = $state(null);

	interface LicenseSettings {
		enableEnterpriseFeatures: boolean;
		licenseKey: string;
	}

	interface LicenseStatus {
		valid: boolean;
	}

	const settings = useQuery<LicenseSettings>(async () => {
		return { enableEnterpriseFeatures: false, licenseKey: "" };
	});

	const licenseStatus = useQuery<LicenseStatus>(async () => {
		return { valid: false };
	});

	$effect(() => {
		if (settings.data?.licenseKey) {
			licenseKey = settings.data.licenseKey;
		}
	});

	const enabled = $derived(settings.data?.enableEnterpriseFeatures ?? false);

	const activateMut = useMutation(
		(key: string) => fetch("/api/v1/license/activate", {
			method: "POST",
			credentials: "include",
			headers: { "Content-Type": "application/json" },
			body: JSON.stringify({ licenseKey: key }),
		}).then(r => { if (!r.ok) throw new Error("Failed to activate"); return r.json(); }),
		{
			onSuccess: () => {
				settings.refetch();
				licenseStatus.refetch();
				showToast(true, "License key activated successfully.");
			},
			onError: (err) => {
				showToast(false, `Failed to activate: ${err}`);
			},
		},
	);

	const deactivateMut = useMutation(
		() => fetch("/api/v1/license/deactivate", {
			method: "POST",
			credentials: "include",
			headers: { "Content-Type": "application/json" },
		}).then(r => { if (!r.ok) throw new Error("Failed to deactivate"); return r.json(); }),
		{
			onSuccess: () => {
				settings.refetch();
				licenseStatus.refetch();
				licenseKey = "";
				showToast(true, "License key deactivated.");
			},
			onError: (err) => {
				showToast(false, `Failed to deactivate: ${err}`);
			},
		},
	);

	const validateMut = useMutation(
		() => fetch("/api/v1/license/validate", {
			method: "POST",
			credentials: "include",
			headers: { "Content-Type": "application/json" },
		}).then(r => { if (!r.ok) throw new Error("Invalid license"); return r.json(); }),
		{
			onSuccess: (data: any) => {
				showToast(data.valid, data.valid ? "License key is valid." : "License key is invalid.");
			},
			onError: (err) => {
				showToast(false, `Failed to validate: ${err}`);
			},
		},
	);

	const updateSettingsMut = useMutation<boolean, any>(
		(enable: boolean) => fetch("/api/v1/license/settings", {
			method: "PUT",
			credentials: "include",
			headers: { "Content-Type": "application/json" },
			body: JSON.stringify({ enableEnterpriseFeatures: enable }),
		}).then(r => { if (!r.ok) throw new Error("Failed to update"); return r.json(); }),
		{
			onSuccess: () => {
				settings.refetch();
				showToast(true, "Enterprise features updated.");
			},
			onError: (err) => {
				showToast(false, `Failed to update: ${err}`);
			},
		},
	);

	function showToast(ok: boolean, message: string) {
		toast = { ok, message };
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<h1 class="text-2xl font-semibold tracking-tight">License</h1>

			<div class="flex flex-col gap-4 rounded-lg border p-4">
				{#if settings.isLoading}
					<div class="flex items-center gap-2 justify-center min-h-[25vh]">
						<Loader2 class="size-6 text-muted-foreground animate-spin" />
						<span class="text-sm text-muted-foreground">Checking license key...</span>
					</div>
				{:else}
					<div class="flex flex-col gap-2">
						<div class="flex items-center gap-2">
							<Key class="size-6 text-muted-foreground" />
							<span class="text-xl font-semibold">License Key</span>
						</div>
						<p class="text-sm text-muted-foreground">
							To unlock extra features you need an enterprise license key.
						</p>
					</div>

					{#if enabled}
						<div class="grid gap-3 md:grid-cols-[1fr_auto] md:items-end">
							<div class="space-y-2">
								<Label for="licenseKey">License Key</Label>
								<Input
									id="licenseKey"
									placeholder="Enter your enterprise license key"
									bind:value={licenseKey}
								/>
							</div>
							<div class="md:justify-self-end flex gap-2">
								{#if licenseStatus.data?.valid}
									<Button variant="outline" disabled={validateMut.isPending} onclick={() => validateMut.mutate()}>
										{#if validateMut.isPending}
											<Loader2 class="size-4 animate-spin" />
										{:else}
											Validate
										{/if}
									</Button>
									<Button variant="destructive" disabled={deactivateMut.isPending} onclick={() => { showDeactivateDialog = true; }}>
										{#if deactivateMut.isPending}
											<Loader2 class="size-4 animate-spin" />
										{:else}
											Deactivate
										{/if}
									</Button>
								{:else}
									<Button disabled={activateMut.isPending || !licenseKey.trim()} onclick={() => activateMut.mutate(licenseKey)}>
										{#if activateMut.isPending}
											<Loader2 class="size-4 animate-spin" />
										{:else}
											Activate
										{/if}
									</Button>
								{/if}
							</div>
						</div>
					{:else}
						<div class="flex flex-col items-center gap-4 justify-center min-h-[30vh] text-center">
							<div class="flex flex-col items-center gap-2 max-w-[400px]">
								<div class="rounded-full bg-muted p-4">
									<ShieldCheck class="size-8 text-muted-foreground" />
								</div>
								<div class="space-y-1">
									<h3 class="text-lg font-semibold">Enterprise Features</h3>
									<p class="text-sm text-muted-foreground">
										Unlock advanced capabilities like SSO, Audit logs, whitelabeling and more.
									</p>
								</div>
							</div>
							<Button disabled={updateSettingsMut.isPending} onclick={() => updateSettingsMut.mutate(true)}>
								{#if updateSettingsMut.isPending}
									<Loader2 class="size-4 animate-spin" />
								{:else}
									Enable Enterprise Features
								{/if}
							</Button>
						</div>
					{/if}
				{/if}
			</div>
		</div>
	</Card>
</div>

<!-- Deactivate confirmation dialog -->
<Dialog open={showDeactivateDialog} onOpenChange={(v) => showDeactivateDialog = v}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Deactivate License Key</DialogTitle>
			<DialogDescription>
				Are you sure you want to deactivate this license key? This will disable enterprise features.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button variant="destructive" onclick={() => { deactivateMut.mutate(); showDeactivateDialog = false; }} disabled={deactivateMut.isPending}>
				{deactivateMut.isPending ? "Deactivating..." : "Deactivate"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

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
