//! Bridge lines become a configuration Arti accepts. No network.
//! ブリッジの行が、Arti の受け付ける設定になることを確かめる。ネットワークは使わない。

use std::path::Path;

use sc_tor::{
    Error, Helper, Listener, SNOWFLAKE_BRIDGES, TorDirs, Transport, bridge_config, check_config,
    transports_of,
};

const OBFS4: &str = "obfs4 192.0.2.7:443 D9A82D2F9C2F65A18407B1D2B764F130847F8B5D \
    cert=bjRaMrr1BRiAW8IE9U5z27fQaYgOhX1UCmOpg2pFpoMvo6ZgQMzLsaTzzQNTlm7hNcb+Sg iat-mode=0";
const HELPER: &str = "/data/app/~~x==/lib/arm64/liblyrebird.so";
const OBFS4_AT: Listener = Listener {
    transport: Transport::Obfs4,
    port: 50001,
};
const SNOWFLAKE_AT: Listener = Listener {
    transport: Transport::Snowflake,
    port: 50002,
};

fn program() -> Option<Helper<'static>> {
    Some(Helper::Program(Path::new(HELPER)))
}

fn dirs() -> TorDirs {
    TorDirs {
        state: "/nonexistent/state".into(),
        cache: "/nonexistent/cache".into(),
    }
}

#[test]
fn no_lines_means_a_direct_connection() {
    assert_eq!(bridge_config(" \n\n", None), Ok(String::new()));
    assert_eq!(check_config(&dirs(), ""), Ok(()));
}

#[test]
fn obfs4_and_snowflake_lines_are_accepted_by_arti() {
    let lines = format!("{OBFS4}\n\n{SNOWFLAKE_BRIDGES}");
    let config = bridge_config(&lines, program()).unwrap();

    assert_eq!(check_config(&dirs(), &config), Ok(()));
    // The helper path is passed literally, `~` and all.
    assert!(config.contains(HELPER));
}

#[test]
fn unknown_transport_is_refused() {
    let helper = program();

    assert_eq!(
        bridge_config("meek_lite 192.0.2.20:80 url=https://x/", helper),
        Err(Error::Config)
    );
    assert_eq!(bridge_config("192.0.2.7:443", helper), Err(Error::Config));
}

#[test]
fn bridges_without_a_helper_program_are_refused() {
    assert_eq!(bridge_config(OBFS4, None), Err(Error::Config));
}

#[test]
fn malformed_line_is_refused_by_arti() {
    let config = bridge_config("obfs4 not-an-address", program()).unwrap();

    assert_eq!(check_config(&dirs(), &config), Err(Error::Config));
}

#[test]
fn a_program_speaks_every_transport() {
    let config = bridge_config(OBFS4, program()).unwrap();

    assert_eq!(
        config,
        format!(
            "[bridges]\nbridges = [\"{OBFS4}\"]\nenabled = true\n\n[[bridges.transports]]\n\
             protocols = [\"obfs4\", \"snowflake\"]\n\n[bridges.transports.path]\n\
             literal = \"{HELPER}\"\n"
        )
    );
}

#[test]
fn a_running_obfs4_is_reached_at_its_port() {
    let config = bridge_config(OBFS4, Some(Helper::Running(&[OBFS4_AT]))).unwrap();

    assert_eq!(
        config,
        format!(
            "[bridges]\nbridges = [\"{OBFS4}\"]\nenabled = true\n\n[[bridges.transports]]\n\
             protocols = [\"obfs4\"]\nproxy_addr = \"127.0.0.1:50001\"\n"
        )
    );
    assert_eq!(check_config(&dirs(), &config), Ok(()));
}

#[test]
fn a_running_snowflake_is_reached_at_its_port() {
    let running = [SNOWFLAKE_AT];
    let config = bridge_config(SNOWFLAKE_BRIDGES, Some(Helper::Running(&running))).unwrap();

    assert!(config.ends_with(
        "[[bridges.transports]]\nprotocols = [\"snowflake\"]\nproxy_addr = \"127.0.0.1:50002\"\n"
    ));
    assert!(!config.contains("obfs4"));
    assert_eq!(check_config(&dirs(), &config), Ok(()));
}

#[test]
fn running_transports_each_have_their_own_port() {
    let lines = format!("{OBFS4}\n{SNOWFLAKE_BRIDGES}");
    let running = [OBFS4_AT, SNOWFLAKE_AT];
    let config = bridge_config(&lines, Some(Helper::Running(&running))).unwrap();

    assert!(config.ends_with(
        "[[bridges.transports]]\nprotocols = [\"obfs4\"]\nproxy_addr = \"127.0.0.1:50001\"\n\n\
         [[bridges.transports]]\nprotocols = [\"snowflake\"]\nproxy_addr = \"127.0.0.1:50002\"\n"
    ));
    assert_eq!(check_config(&dirs(), &config), Ok(()));
}

#[test]
fn a_line_whose_transport_does_not_run_is_refused() {
    let lines = format!("{OBFS4}\n{SNOWFLAKE_BRIDGES}");

    assert_eq!(
        bridge_config(&lines, Some(Helper::Running(&[OBFS4_AT]))),
        Err(Error::Config)
    );
    assert_eq!(
        bridge_config(OBFS4, Some(Helper::Running(&[]))),
        Err(Error::Config)
    );
}

#[test]
fn the_transports_of_bridge_lines_are_listed_once() {
    let lines = format!("{SNOWFLAKE_BRIDGES}\n{OBFS4}\n{OBFS4}");

    assert_eq!(transports_of(""), Ok(vec![]));
    assert_eq!(transports_of(OBFS4), Ok(vec![Transport::Obfs4]));
    assert_eq!(
        transports_of(&lines),
        Ok(vec![Transport::Snowflake, Transport::Obfs4])
    );
    assert_eq!(transports_of("meek_lite 192.0.2.20:80"), Err(Error::Config));
}
