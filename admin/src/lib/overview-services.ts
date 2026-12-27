import type { OverviewDomain, OverviewService } from "$lib/api/client";

export const PAGE_SIZE = 25;

export interface ServiceFilter {
	search: string;
	type: string;
	status: string;
	projectId: string;
}

export const noFilter: ServiceFilter = { search: "", type: "", status: "", projectId: "" };

export function serviceHref(s: {
	project_id: string;
	environment_id: string;
	service_type: string;
	id: string;
}): string {
	return `/dashboard/project/${encodeURIComponent(s.project_id)}/environment/${encodeURIComponent(s.environment_id)}/${encodeURIComponent(s.service_type)}/${encodeURIComponent(s.id)}`;
}

export function environmentHref(projectId: string, environmentId: string): string {
	return `/dashboard/project/${encodeURIComponent(projectId)}/environment/${encodeURIComponent(environmentId)}`;
}

export function domainServiceHref(d: OverviewDomain): string {
	return serviceHref({ ...d, id: d.service_id });
}

export function filterServices(rows: OverviewService[], filter: ServiceFilter): OverviewService[] {
	const term = filter.search.trim().toLowerCase();
	return rows.filter(
		(row) =>
			(!filter.type || row.service_type === filter.type) &&
			(!filter.status || row.status === filter.status) &&
			(!filter.projectId || row.project_id === filter.projectId) &&
			(!term ||
				[row.name, row.app_name, row.project_name, row.environment_name].some((v) =>
					v.toLowerCase().includes(term),
				)),
	);
}

export function paginate<T>(rows: T[], page: number, size = PAGE_SIZE) {
	const pages = Math.max(1, Math.ceil(rows.length / size));
	const current = Math.min(Math.max(1, page), pages);
	return { rows: rows.slice((current - 1) * size, current * size), page: current, pages };
}
