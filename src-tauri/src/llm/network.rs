//! Routing is a saved choice for one model, never an automatic failure fallback.
use reqwest::{Client, ClientBuilder};

use super::ResolvedModelConfig;

pub(crate) fn normalize_network_mode(value: Option<&str>) -> Result<&'static str, String> {
    match value {
        None | Some("DEFAULT") => Ok("DEFAULT"),
        Some("DIRECT") => Ok("DIRECT"),
        _ => Err("模型网络连接方式无效，请选择跟随环境或直连".into()),
    }
}

pub(crate) fn model_client_builder(model: &ResolvedModelConfig) -> Result<ClientBuilder, String> {
    let builder = Client::builder();
    match normalize_network_mode(model.network_mode.as_deref())? {
        "DIRECT" => Ok(builder.no_proxy()),
        // Preserve the existing process proxy environment. Do not enable new
        // platform proxy discovery, change global settings or infer from hosts.
        _ => Ok(builder),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_routing_is_default_and_invalid_modes_do_not_echo_input() {
        assert_eq!(normalize_network_mode(None).unwrap(), "DEFAULT");
        assert_eq!(normalize_network_mode(Some("DIRECT")).unwrap(), "DIRECT");
        for invalid in [
            "",
            "direct",
            "SYSTEM",
            "https://private:secret@example.invalid",
            "AUTO_FALLBACK",
        ] {
            assert_eq!(
                normalize_network_mode(Some(invalid)).unwrap_err(),
                "模型网络连接方式无效，请选择跟随环境或直连"
            );
        }
    }
}
