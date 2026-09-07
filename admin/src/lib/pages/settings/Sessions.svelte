<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { ArrowUpDown, Loader2, LogOut, Smartphone } from "lucide-svelte";
	import { Badge } from "$lib/components/ui/badge";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import {
		Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle,
	} from "$lib/components/ui/dialog";
	import { usersApi, type UserSession } from "$lib/api/client";

	// Mirrors dokploy/components/dashboard/settings/sessions/show-sessions.tsx.
	// Divergences (logged in docs/ui-divergence.md): no TanStack Table
	// (dependency not in the admin stack) — sort/pagination/user-filter by
	// member list omitted; native select instead of shadcn Select.
	const sessions = useQuery(() => usersApi.listSessions());

	let statusFilter = $state<"all" | "active" | "expired">("all");
	let globalFilter = $state("");
	let revoking: UserSession | null = $state(null);

	const revokeMut = useMutation(
		(id: string) => usersApi.revokeSession(id),
		{
			onSuccess: () => {
				revoking = null;
				sessions.refetch();
			},
		},
	);

	function parseUserAgent(ua: string): string {
		if (ua.includes("Chrome/") && !ua.includes("Edg/")) return "Chrome";
		if (ua.includes("Edg/")) return "Edge";
		if (ua.includes("Firefox/")) return "Firefox";
		if (ua.includes("Safari/") && !ua.includes("Chrome/")) return "Safari";
		if (ua.includes("curl/") || ua.includes("wget/")) return "CLI";
		return ua.slice(0, 40) + (ua.length > 40 ? "..." : "");
	}

	function formatDate(value: string | null): string {
		if (!value) return "-";
		const d = new Date(value);
		return d.toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
	}

	function isExpired(s: UserSession): boolean {
		return new Date(s.expires_at).getTime() <= Date.now();
	}

	let filtered = $derived.by(() => {
		let list = sessions.data ?? [];
		if (statusFilter !== "all") {
			list = list.filter((s) => (statusFilter === "expired" ? isExpired(s) : !isExpired(s)));
		}
		const query = globalFilter.trim().toLowerCase();
		if (query) {
			list = list.filter((s) =>
				[s.ip_address, s.user_agent ? parseUserAgent(s.user_agent) : null]
					.filter(Boolean)
					.some((field) => field?.toLowerCase().includes(query)),
			);
		}
		return list;
	});
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl max-w-6xl mx-auto">
		<div class="rounded-xl bg-background shadow-md">
			<div class="flex flex-col gap-1.5 p-6">
				<h1 class="text-xl font-semibold flex flex-row gap-2">
					<Smartphone class="size-6 text-muted-foreground self-center" />
					Sessions
				</h1>
				<p class="text-sm text-muted-foreground">
					Manage your active sessions. Revoke sessions to force logout.
				</p>
			</div>
			<div class="flex flex-col gap-4 py-8 px-6 border-t">
				{#if sessions.isLoading}
					<div class="flex flex-row gap-2 items-center justify-center text-sm text-muted-foreground min-h-[25vh]">
						<span>Loading...</span>
						<Loader2 class="animate-spin size-4" />
					</div>
				{:else if !sessions.data || sessions.data.length === 0}
					<div class="flex flex-col items-center gap-3 min-h-[25vh] justify-center">
						<Smartphone class="size-8 self-center text-muted-foreground" />
						<span class="text-base text-muted-foreground">No sessions found</span>
					</div>
				{:else}
					<div class="flex flex-wrap items-center gap-2">
						<Input
							placeholder="Search by IP, device..."
							bind:value={globalFilter}
							class="max-w-xs"
						/>
						<select
							class="dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 h-9 rounded-lg border bg-transparent px-2.5 py-1 text-base transition-colors md:text-sm w-[150px] outline-none"
							bind:value={statusFilter}
							aria-label="Filter by status"
						>
							<option value="all">All statuses</option>
							<option value="active">Active</option>
							<option value="expired">Expired</option>
						</select>
					</div>
					<div class="rounded-md border overflow-x-auto">
						<table class="w-full caption-bottom text-sm">
							<thead class="[&_tr]:border-b">
								<tr class="border-t bg-muted/50 font-medium [&>tr]:last:border-b-0">
									<th class="h-12 px-4 text-left align-middle font-medium whitespace-nowrap text-foreground">
										<span class="inline-flex items-center gap-2">User <ArrowUpDown class="size-3.5 text-muted-foreground" /></span>
									</th>
									<th class="h-12 px-4 text-left align-middle font-medium whitespace-nowrap text-foreground hidden md:table-cell">IP Address</th>
									<th class="h-12 px-4 text-left align-middle font-medium whitespace-nowrap text-foreground hidden lg:table-cell">Device</th>
									<th class="h-12 px-4 text-left align-middle font-medium whitespace-nowrap text-foreground">Status</th>
									<th class="h-12 px-4 text-left align-middle font-medium whitespace-nowrap text-foreground">Active Since</th>
									<th class="h-12 px-4 text-left align-middle font-medium whitespace-nowrap text-foreground">Expires</th>
									<th class="h-12 px-4 text-right align-middle font-medium whitespace-nowrap text-foreground">Actions</th>
								</tr>
							</thead>
							<tbody class="[&_tr:last-child]:border-0">
								{#if filtered.length === 0}
									<tr class="border-b transition-colors hover:bg-muted/50">
										<td colspan="7" class="p-4 align-middle whitespace-nowrap h-24 text-center text-muted-foreground">
											No sessions match your filters.
										</td>
									</tr>
								{:else}
									{#each filtered as session (session.id)}
										<tr class="border-b transition-colors hover:bg-muted/50">
											<td class="p-4 align-middle whitespace-nowrap">
												<div class="flex items-center gap-1">
													{#if session.impersonated_by}
														<span>Impersonated session</span>
													{:else}
														<span>This account</span>
													{/if}
													{#if session.is_current}
														<Badge variant="secondary" class="ml-1 text-xs">Current</Badge>
													{/if}
												</div>
											</td>
											<td class="p-4 align-middle whitespace-nowrap hidden md:table-cell">
												<span class="font-mono text-sm">{session.ip_address || "-"}</span>
											</td>
											<td class="p-4 align-middle whitespace-nowrap hidden lg:table-cell">
												<span class="max-w-[200px] truncate text-sm text-muted-foreground block">
													{session.user_agent ? parseUserAgent(session.user_agent) : "-"}
												</span>
											</td>
											<td class="p-4 align-middle whitespace-nowrap">
												{#if isExpired(session)}
													<Badge variant="outline" class="text-xs">Expired</Badge>
												{:else}
													<Badge variant="outline" class="text-xs border-emerald-200 bg-emerald-50 text-emerald-700">Active</Badge>
												{/if}
											</td>
											<td class="p-4 align-middle whitespace-nowrap">
												<span class="text-sm text-muted-foreground">{formatDate(session.created_at)}</span>
											</td>
											<td class="p-4 align-middle whitespace-nowrap">
												<span class="text-sm text-muted-foreground">{formatDate(session.expires_at)}</span>
											</td>
											<td class="p-4 align-middle whitespace-nowrap text-right">
												{#if !session.is_current}
													<Button
														variant="ghost"
														size="icon"
														class="h-8 w-8"
														disabled={revokeMut.isPending}
														onclick={() => (revoking = session)}
														aria-label="Revoke session"
													>
														<LogOut class="h-4 w-4 text-red-500" />
													</Button>
												{/if}
											</td>
										</tr>
									{/each}
								{/if}
							</tbody>
						</table>
					</div>
				{/if}
			</div>
		</div>
	</Card>
</div>

<Dialog open={revoking !== null} onOpenChange={(v) => { if (!v) revoking = null; }}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Revoke Session</DialogTitle>
			<DialogDescription>
				Force logout for this session ({parseUserAgent(revoking?.user_agent ?? "")})? The device will need to sign in again.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<Button variant="outline" onclick={() => (revoking = null)}>Cancel</Button>
			<Button variant="destructive" onclick={() => revoking && revokeMut.mutate(revoking.id)} disabled={revokeMut.isPending}>
				{revokeMut.isPending ? "Revoking..." : "Revoke"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
