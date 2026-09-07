<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { MonitorSmartphone, LogOut } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import {
		Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle,
	} from "$lib/components/ui/dialog";
	import { usersApi, type UserSession } from "$lib/api/client";

	const sessions = useQuery(() => usersApi.listSessions());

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

	function parseUserAgent(ua: string | null): string {
		if (!ua) return "-";
		if (ua.includes("Firefox/")) return "Firefox";
		if (ua.includes("Edg/")) return "Edge";
		if (ua.includes("Chrome/")) return "Chrome";
		if (ua.includes("Safari/") && !ua.includes("Chrome")) return "Safari";
		return ua.slice(0, 40);
	}

	function formatDate(value: string | null): string {
		if (!value) return "-";
		const d = new Date(value);
		return d.toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
	}

	function isExpired(s: UserSession): boolean {
		return new Date(s.expires_at).getTime() <= Date.now();
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-1">
				<h1 class="text-2xl font-semibold tracking-tight">Sessions</h1>
				<p class="text-sm text-muted-foreground">
					Devices currently signed in to your account. Revoke any session you don't recognize.
				</p>
			</div>

			{#if sessions.isLoading}
				<div class="animate-pulse flex flex-col gap-3">
					{#each Array(4) as _}
						<div class="h-14 bg-muted rounded-lg"></div>
					{/each}
				</div>
			{:else if sessions.error}
				<div class="rounded-lg border bg-red-50 border-red-200 text-red-700 px-4 py-3 text-sm">
					Failed to load sessions.
				</div>
			{:else if !sessions.data?.length}
				<div class="flex flex-col items-center justify-center gap-4 py-20 text-center">
					<MonitorSmartphone class="size-10 text-muted-foreground/40" />
					<p class="text-sm text-muted-foreground">No active sessions found.</p>
				</div>
			{:else}
				<div class="rounded-xl border overflow-hidden">
					<div class="grid grid-cols-[1fr_140px_100px_150px_150px_60px] gap-4 px-5 py-3 border-b text-xs text-muted-foreground font-medium uppercase tracking-wider bg-muted/40">
						<span>Device</span>
						<span>IP Address</span>
						<span>Status</span>
						<span>Active Since</span>
						<span>Expires</span>
						<span class="text-right">Actions</span>
					</div>
					<div class="divide-y">
						{#each sessions.data as session (session.id)}
							<div class="grid grid-cols-[1fr_140px_100px_150px_150px_60px] gap-4 px-5 py-3.5 items-center hover:bg-muted/40 transition-colors">
								<div class="flex items-center gap-2 min-w-0">
									<span class="max-w-[200px] truncate text-sm">{parseUserAgent(session.user_agent)}</span>
									{#if session.is_current}
										<span class="text-xs text-muted-foreground rounded border px-1.5 py-0.5">this device</span>
									{/if}
									{#if session.impersonated_by}
										<span class="text-xs text-amber-700 rounded border px-1.5 py-0.5">impersonated</span>
									{/if}
								</div>
								<span class="text-sm text-muted-foreground truncate">{session.ip_address ?? "-"}</span>
								<span>
									{#if isExpired(session)}
										<span class="text-xs px-2 py-0.5 rounded-full border">Expired</span>
									{:else}
										<span class="text-xs px-2 py-0.5 rounded-full bg-emerald-100 text-emerald-700">Active</span>
									{/if}
								</span>
								<span class="text-sm text-muted-foreground whitespace-nowrap">{formatDate(session.created_at)}</span>
								<span class="text-sm text-muted-foreground whitespace-nowrap">{formatDate(session.expires_at)}</span>
								<span class="flex justify-end">
									{#if !session.is_current}
										<Button
											variant="ghost"
											size="icon"
											class="size-8"
											disabled={revokeMut.isPending}
											onclick={() => (revoking = session)}
											aria-label="Revoke session"
										>
											<LogOut class="size-4 text-red-500" />
										</Button>
									{/if}
								</span>
							</div>
						{/each}
					</div>
				</div>
			{/if}
		</div>
	</Card>
</div>

<Dialog open={revoking !== null} onOpenChange={(v) => { if (!v) revoking = null; }}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Revoke Session</DialogTitle>
			<DialogDescription>
				Force logout for this device ({parseUserAgent(revoking?.user_agent ?? null)})? The device will need to sign in again.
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
