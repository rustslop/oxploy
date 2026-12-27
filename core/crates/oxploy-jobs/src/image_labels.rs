use std::collections::HashMap;

const ENABLE: &str = "traefik.enable";
const NO_ENTRYPOINT: &str = "oxploy-disabled";

fn router_of(label: &str) -> Option<String> {
    let mut parts = label.split('.');
    let (first, protocol, routers, name) =
        (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    (first == "traefik" && matches!(protocol, "http" | "tcp" | "udp") && routers == "routers")
        .then(|| format!("traefik.{protocol}.routers.{name}"))
}

pub fn enables_proxy(labels: &HashMap<String, String>) -> bool {
    labels.get(ENABLE).is_some_and(|value| value.eq_ignore_ascii_case("true"))
}

pub fn override_image_routes(
    labels: &mut HashMap<String, String>,
    image_labels: &HashMap<String, String>,
) {
    if !enables_proxy(labels) {
        labels.entry(ENABLE.to_owned()).or_insert_with(|| "false".to_owned());
        return;
    }
    let own: Vec<String> = labels.keys().filter_map(|label| router_of(label)).collect();
    for router in image_labels.keys().filter_map(|label| router_of(label)) {
        if !own.contains(&router) {
            labels.insert(format!("{router}.entrypoints"), NO_ENTRYPOINT.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    #[test]
    fn a_container_with_no_routing_of_its_own_is_hidden_from_the_proxy() {
        let mut labels = map(&[("app", "x")]);
        override_image_routes(&mut labels, &map(&[("traefik.enable", "true")]));
        assert_eq!(labels.get(ENABLE).map(String::as_str), Some("false"));
    }

    #[test]
    fn only_routers_the_image_alone_names_are_disabled() {
        let mut labels =
            map(&[("traefik.enable", "true"), ("traefik.http.routers.mine.rule", "r")]);
        let image = map(&[
            ("traefik.http.routers.theirs.rule", "Host(`other`)"),
            ("traefik.http.routers.mine.rule", "x"),
        ]);
        override_image_routes(&mut labels, &image);
        assert_eq!(
            labels.get("traefik.http.routers.theirs.entrypoints").map(String::as_str),
            Some(NO_ENTRYPOINT)
        );
        assert!(!labels.contains_key("traefik.http.routers.mine.entrypoints"));
    }
}
