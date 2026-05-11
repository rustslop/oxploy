<script lang="ts">
	import { Container, Image, Network, HardDrive, Box } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";

	const tabs = [
		{ id: "containers", label: "Containers", icon: Container },
		{ id: "images", label: "Images", icon: Box },
		{ id: "networks", label: "Networks", icon: Network },
		{ id: "volumes", label: "Volumes", icon: HardDrive },
	] as const;

	type TabId = (typeof tabs)[number]["id"];

	let activeTab = $state<TabId>("containers");

	// ---------- Mock data ----------

	const containers = [
		{ name: "nginx-proxy", image: "nginx:1.27-alpine", status: "running", cpu: "0.04%", memory: "24.5 MiB", ports: "0.0.0.0:80->80/tcp, 0.0.0.0:443->443/tcp", created: "2 hours ago" },
		{ name: "api-server", image: "oxploy/api:latest", status: "running", cpu: "1.28%", memory: "112.3 MiB", ports: "0.0.0.0:3000->3000/tcp", created: "45 minutes ago" },
		{ name: "postgres-db", image: "postgres:16-alpine", status: "running", cpu: "0.12%", memory: "58.7 MiB", ports: "5432/tcp", created: "3 hours ago" },
		{ name: "redis-cache", image: "redis:7-alpine", status: "running", cpu: "0.01%", memory: "8.2 MiB", ports: "6379/tcp", created: "3 hours ago" },
		{ name: "worker-queue", image: "oxploy/worker:latest", status: "exited", cpu: "0%", memory: "0 B", ports: "-", created: "1 day ago" },
	];

	const images = [
		{ repository: "nginx", tag: "1.27-alpine", id: "sha256:a8758…d3f2", size: "44.3 MiB", created: "5 days ago" },
		{ repository: "postgres", tag: "16-alpine", id: "sha256:b10c4…e91a", size: "233.7 MiB", created: "1 week ago" },
		{ repository: "redis", tag: "7-alpine", id: "sha256:c7b6f…a412", size: "40.1 MiB", created: "1 week ago" },
		{ repository: "oxploy/api", tag: "latest", id: "sha256:d9e2a…b78c", size: "128.5 MiB", created: "45 minutes ago" },
		{ repository: "oxploy/worker", tag: "latest", id: "sha256:4f6a1…c5d0", size: "126.8 MiB", created: "1 day ago" },
	];

	const networks = [
		{ name: "dokploy-network", driver: "overlay", scope: "swarm", attachable: true },
		{ name: "dokploy-network_default", driver: "bridge", scope: "local", attachable: true },
		{ name: "host", driver: "host", scope: "local", attachable: false },
		{ name: "bridge", driver: "bridge", scope: "local", attachable: false },
	];

	const volumes = [
		{ name: "postgres-data", driver: "local", mountpoint: "/var/lib/docker/volumes/postgres-data/_data", size: "1.2 GiB" },
		{ name: "redis-data", driver: "local", mountpoint: "/var/lib/docker/volumes/redis-data/_data", size: "48.5 MiB" },
		{ name: "traefik-certs", driver: "local", mountpoint: "/var/lib/docker/volumes/traefik-certs/_data", size: "12.3 MiB" },
		{ name: "dokploy-monitoring", driver: "local", mountpoint: "/var/lib/docker/volumes/dokploy-monitoring/_data", size: "340.8 MiB" },
	];

	const statusDot: Record<string, string> = {
		running: "bg-emerald-500",
		exited: "bg-red-500",
		paused: "bg-amber-500",
		restarting: "bg-amber-500",
		created: "bg-muted-foreground/40",
	};
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<!-- Header -->
			<div class="flex items-center gap-3">
				<Container class="size-5 text-muted-foreground" />
				<h1 class="text-3xl font-semibold tracking-tight">Docker</h1>
			</div>

			<!-- Tabs -->
			<div class="flex gap-1 border-b">
				{#each tabs as tab (tab.id)}
					{@const Icon = tab.icon}
					<button
						class="flex items-center gap-2 px-4 py-2.5 text-sm font-medium border-b-2 transition-colors {activeTab === tab.id
							? "border-foreground text-foreground"
							: "border-transparent text-muted-foreground hover:text-foreground hover:border-muted-foreground/40"}"
						onclick={() => (activeTab = tab.id)}
					>
						<Icon class="size-4" />
						{tab.label}
					</button>
				{/each}
			</div>

			<!-- Tab content -->
			<div class="flex-1 overflow-auto">
				{#if activeTab === "containers"}
					<div class="rounded-xl border">
						<div class="overflow-x-auto">
							<table class="w-full text-sm">
								<thead>
									<tr class="border-b bg-muted/30">
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Name</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Image</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Status</th>
										<th class="text-right font-medium px-4 py-3 text-muted-foreground">CPU %</th>
										<th class="text-right font-medium px-4 py-3 text-muted-foreground">Memory</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground hidden xl:table-cell">Ports</th>
										<th class="text-right font-medium px-4 py-3 text-muted-foreground hidden lg:table-cell">Created</th>
									</tr>
								</thead>
								<tbody class="divide-y">
									{#each containers as c (c.name)}
										<tr class="hover:bg-muted/40 transition-colors">
											<td class="px-4 py-3 font-medium">{c.name}</td>
											<td class="px-4 py-3 text-muted-foreground font-mono text-xs">{c.image}</td>
											<td class="px-4 py-3">
												<span class="inline-flex items-center gap-1.5">
													<span class="size-2 rounded-full {statusDot[c.status] ?? statusDot.created}" aria-hidden="true"></span>
													{c.status}
												</span>
											</td>
											<td class="px-4 py-3 text-right tabular-nums">{c.cpu}</td>
											<td class="px-4 py-3 text-right tabular-nums">{c.memory}</td>
											<td class="px-4 py-3 text-muted-foreground font-mono text-xs hidden xl:table-cell">{c.ports}</td>
											<td class="px-4 py-3 text-right text-muted-foreground hidden lg:table-cell">{c.created}</td>
										</tr>
									{/each}
								</tbody>
							</table>
						</div>
					</div>
				{:else if activeTab === "images"}
					<div class="rounded-xl border">
						<div class="overflow-x-auto">
							<table class="w-full text-sm">
								<thead>
									<tr class="border-b bg-muted/30">
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Repository</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Tag</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground hidden md:table-cell">Image ID</th>
										<th class="text-right font-medium px-4 py-3 text-muted-foreground">Size</th>
										<th class="text-right font-medium px-4 py-3 text-muted-foreground hidden lg:table-cell">Created</th>
									</tr>
								</thead>
								<tbody class="divide-y">
									{#each images as img (img.id)}
										<tr class="hover:bg-muted/40 transition-colors">
											<td class="px-4 py-3 font-medium">{img.repository}</td>
											<td class="px-4 py-3"><span class="font-mono text-xs bg-muted px-1.5 py-0.5 rounded">{img.tag}</span></td>
											<td class="px-4 py-3 text-muted-foreground font-mono text-xs hidden md:table-cell">{img.id}</td>
											<td class="px-4 py-3 text-right tabular-nums">{img.size}</td>
											<td class="px-4 py-3 text-right text-muted-foreground hidden lg:table-cell">{img.created}</td>
										</tr>
									{/each}
								</tbody>
							</table>
						</div>
					</div>
				{:else if activeTab === "networks"}
					<div class="rounded-xl border">
						<div class="overflow-x-auto">
							<table class="w-full text-sm">
								<thead>
									<tr class="border-b bg-muted/30">
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Name</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Driver</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground hidden sm:table-cell">Scope</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Attachable</th>
									</tr>
								</thead>
								<tbody class="divide-y">
									{#each networks as net (net.name)}
										<tr class="hover:bg-muted/40 transition-colors">
											<td class="px-4 py-3 font-medium">{net.name}</td>
											<td class="px-4 py-3"><span class="font-mono text-xs bg-muted px-1.5 py-0.5 rounded">{net.driver}</span></td>
											<td class="px-4 py-3 text-muted-foreground hidden sm:table-cell">{net.scope}</td>
											<td class="px-4 py-3">
												{#if net.attachable}
													<span class="inline-flex items-center gap-1 text-emerald-600 text-xs font-medium">Yes</span>
												{:else}
													<span class="text-muted-foreground text-xs">No</span>
												{/if}
											</td>
										</tr>
									{/each}
								</tbody>
							</table>
						</div>
					</div>
				{:else if activeTab === "volumes"}
					<div class="rounded-xl border">
						<div class="overflow-x-auto">
							<table class="w-full text-sm">
								<thead>
									<tr class="border-b bg-muted/30">
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Name</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground">Driver</th>
										<th class="text-left font-medium px-4 py-3 text-muted-foreground hidden md:table-cell">Mountpoint</th>
										<th class="text-right font-medium px-4 py-3 text-muted-foreground">Size</th>
									</tr>
								</thead>
								<tbody class="divide-y">
									{#each volumes as vol (vol.name)}
										<tr class="hover:bg-muted/40 transition-colors">
											<td class="px-4 py-3 font-medium">{vol.name}</td>
											<td class="px-4 py-3"><span class="font-mono text-xs bg-muted px-1.5 py-0.5 rounded">{vol.driver}</span></td>
											<td class="px-4 py-3 text-muted-foreground font-mono text-xs hidden md:table-cell truncate max-w-[320px]">{vol.mountpoint}</td>
											<td class="px-4 py-3 text-right tabular-nums">{vol.size}</td>
										</tr>
									{/each}
								</tbody>
							</table>
						</div>
					</div>
				{/if}
			</div>
		</div>
	</Card>
</div>
