<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import {
		Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogClose,
	} from "$lib/components/ui/dialog";
	import { ShieldCheck } from "lucide-svelte";
	import { certificatesApi, type Certificate } from "$lib/api/client";
	import DataTable from "$lib/components/DataTable.svelte";
	import type { ColumnDef } from "@tanstack/svelte-table";
	import { renderSnippet } from "@tanstack/svelte-table";

	let deleteOpen = $state(false);
	let deletingCert: Certificate | null = $state(null);
	let isDeleting = $state(false);

	const certificates = useQuery(() => certificatesApi.list());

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

	const columns = $derived<ColumnDef<any, Certificate>[]>([
		{
			accessorKey: "name",
			header: "Name",
		},
		{
			accessorKey: "certificate_type",
			header: "Type",
			cell: ({ row }: any) => row.original.certificate_type,
		},
		{
			accessorKey: "expires_at",
			header: "Expires",
			cell: ({ row }: any) => formatExpiry(row.original.expires_at),
		},
		{
			accessorKey: "created_at",
			header: "Created",
			cell: ({ row }: any) => formatDate(row.original.created_at),
		},
		{
			id: "actions",
			header: "Actions",
			cell: ({ row }: any) => renderSnippet(certActionsSnippet, { cert: row.original }),
		},
	]);
</script>

{#snippet certActionsSnippet({ cert }: { cert: Certificate })}
	<div class="flex justify-end">
		<Button
			variant="ghost"
			size="sm"
			class="text-red-600 hover:text-red-600"
			onclick={() => { deletingCert = cert; deleteOpen = true; }}
		>
			Delete
		</Button>
	</div>
{/snippet}

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex items-center justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Certificates</h1>
			</div>

			{#if certificates.isLoading}
				<div class="animate-pulse flex flex-col gap-3">
					{#each Array(3) as _}
						<div class="h-14 bg-muted rounded-lg"></div>
					{/each}
				</div>
			{:else}
				<DataTable
					{columns}
					data={certificates.data ?? []}
					searchKeys={["name"]}
					pageSize={10}
					searchable
					searchPlaceholder="Search certificates..."
					emptyMessage="No certificates found"
				/>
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
