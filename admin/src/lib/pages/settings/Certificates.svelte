<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Textarea } from "$lib/components/ui/textarea";
	import { Card } from "$lib/components/ui/card";
	import {
		Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger, DialogClose,
	} from "$lib/components/ui/dialog";
	import { ShieldCheck, Upload, Plus } from "lucide-svelte";
	import { certificatesApi, type Certificate } from "$lib/api/client";

	let deleteOpen = $state(false);
	let deletingCert: Certificate | null = $state(null);
	let isDeleting = $state(false);

	const certificates = useQuery(() => certificatesApi.list());

	// plan task 19 — custom certificate upload (proxy-domains task 4):
	// chain + private key are written to the proxy and the key encrypted at rest.
	let uploadOpen = $state(false);
	let uploadName = $state("");
	let uploadChain = $state("");
	let uploadKey = $state("");
	let isUploading = $state(false);

	async function handleUpload() {
		if (!uploadName.trim() || !uploadChain.trim() || !uploadKey.trim()) return;
		isUploading = true;
		try {
			await certificatesApi.upload({
				name: uploadName.trim(),
				certificate_chain: uploadChain.trim(),
				// J-51 (run 6): snake_case wire field (was the camelCase outlier).
				private_key: uploadKey.trim(),
				organization_id: "default",
			});
			uploadOpen = false;
			uploadName = "";
			uploadChain = "";
			uploadKey = "";
			await certificates.refetch();
		} catch (e) {
			console.error("Failed to upload certificate:", e);
		} finally {
			isUploading = false;
		}
	}

	async function handleDelete() {
		if (!deletingCert) return;
		isDeleting = true;
		try {
			await certificatesApi.delete(deletingCert.id);
			deleteOpen = false;
			deletingCert = null;
			await certificates.refetch();
		} catch (e) {
			console.error("Failed to delete certificate:", e);
		} finally {
			isDeleting = false;
		}
	}

	function formatDate(iso: string): string {
		try {
			return new Date(iso).toLocaleDateString("en-US", { month: "short", day: "numeric", year: "numeric" });
		} catch {
			return iso;
		}
	}

	function formatExpiry(iso: string | null): string {
		if (!iso) return "—";
		try {
			const date = new Date(iso);
			const now = new Date();
			const isExpired = date < now;
			const formatted = formatDate(iso);
			return isExpired ? `${formatted} (expired)` : formatted;
		} catch {
			return iso;
		}
	}

	const typeBadge: Record<string, string> = {
		letsencrypt: "bg-emerald-100 text-emerald-700",
		custom: "bg-amber-100 text-amber-700",
		none: "bg-muted text-muted-foreground",
	};
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex items-center justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Certificates</h1>
				<Dialog open={uploadOpen} onOpenChange={(v) => uploadOpen = v}>
					<DialogTrigger>
						<Button>
							<Upload class="size-4" />
							Upload Certificate
						</Button>
					</DialogTrigger>
					<DialogContent class="sm:max-w-lg">
						<DialogHeader>
							<DialogTitle>Upload Custom Certificate</DialogTitle>
							<DialogDescription>
								The chain and private key are written to the proxy; the key is encrypted at rest and never shown again.
							</DialogDescription>
						</DialogHeader>
						<div class="flex flex-col gap-4 py-4">
							<div class="flex flex-col gap-2">
								<Label for="cert-name">Name</Label>
								<Input id="cert-name" placeholder="example.com" bind:value={uploadName} />
							</div>
							<div class="flex flex-col gap-2">
								<Label for="cert-chain">Certificate Chain (PEM)</Label>
								<Textarea id="cert-chain" rows="5" placeholder="-----BEGIN CERTIFICATE-----" bind:value={uploadChain} />
							</div>
							<div class="flex flex-col gap-2">
								<Label for="cert-key">Private Key (PEM)</Label>
								<Textarea id="cert-key" rows="4" placeholder="-----BEGIN PRIVATE KEY-----" bind:value={uploadKey} />
							</div>
						</div>
						<DialogFooter>
							<DialogClose>
								<Button variant="outline">Cancel</Button>
							</DialogClose>
							<Button onclick={handleUpload} disabled={!uploadName.trim() || !uploadChain.trim() || !uploadKey.trim() || isUploading}>
								{isUploading ? "Uploading..." : "Upload"}
							</Button>
						</DialogFooter>
					</DialogContent>
				</Dialog>
			</div>

			{#if certificates.isLoading}
				<div class="animate-pulse flex flex-col gap-3">
					{#each Array(3) as _}
						<div class="h-14 bg-muted rounded-lg"></div>
					{/each}
				</div>
			{:else if !certificates.data?.length}
				<div class="flex flex-col items-center justify-center gap-4 py-20 text-center">
					<ShieldCheck class="size-10 text-muted-foreground/40" />
					<div>
						<p class="text-sm font-medium">No certificates</p>
						<p class="text-xs text-muted-foreground mt-1">
							TLS certificates are auto-generated when you enable HTTPS on an application.
						</p>
					</div>
				</div>
			{:else}
				<div class="rounded-xl border">
					<table class="w-full text-sm">
						<thead>
							<tr class="border-b bg-muted/50">
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Name</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Type</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Expires</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Created</th>
								<th class="text-right px-5 py-3 font-medium text-muted-foreground"></th>
							</tr>
						</thead>
						<tbody class="divide-y">
							{#each certificates.data as cert (cert.id)}
								<tr class="hover:bg-muted/40 transition-colors">
									<td class="px-5 py-3">
										<div class="flex items-center gap-3">
											<ShieldCheck class="size-4 text-muted-foreground" />
											<span class="font-medium">{cert.name}</span>
										</div>
									</td>
									<td class="px-5 py-3">
										<span class="text-xs px-2 py-0.5 rounded-full {typeBadge[cert.certificate_type] ?? typeBadge.none}">
											{cert.certificate_type}
										</span>
									</td>
									<td class="px-5 py-3 text-muted-foreground">{formatExpiry(cert.expires_at)}</td>
									<td class="px-5 py-3 text-muted-foreground">{formatDate(cert.created_at)}</td>
									<td class="px-5 py-3 text-right">
										<Button
											variant="ghost"
											size="sm"
											class="text-red-600 hover:text-red-600"
											onclick={() => { deletingCert = cert; deleteOpen = true; }}
										>
											Delete
										</Button>
									</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
			{/if}
		</div>
	</Card>
</div>

<Dialog open={deleteOpen} onOpenChange={(v) => deleteOpen = v}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Delete Certificate</DialogTitle>
			<DialogDescription>
				Are you sure you want to remove "{deletingCert?.name}"? Applications using this certificate will lose HTTPS.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button variant="destructive" onclick={handleDelete} disabled={isDeleting}>
				{isDeleting ? "Deleting..." : "Delete"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
