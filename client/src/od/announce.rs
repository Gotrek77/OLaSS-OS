// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! How computers find this laptop: the mDNS services, as a file for avahi-daemon
//! (`/etc/avahi/services`), and the laptop's name.

use super::BASE_PORT;
use olass_secure::{PAIR_PORT_OFFSET, PAIR_SERVICE, TLS_PORT_OFFSET, TLS_SERVICE};
use opendisplay_proto::SERVICE_TYPE;
use opendisplay_proto::version::PV;
use std::path::Path;

const DMI: &str = "/sys/class/dmi/id";
/// DMI fields that may hold the model, best first: on ThinkPads `product_name` is a code.
const MODEL_FIELDS: [&str; 3] = ["product_family", "product_version", "product_name"];
/// What firmware says when nobody filled the field in.
const PLACEHOLDERS: [&str; 7] = ["o.e.m.", "to be filled", "default string", "system", "not ", "none", "unknown"];
/// The longest mDNS service name, in bytes.
const MAX_NAME: usize = 63;

/// The laptop's model, for people: "OLaSS ThinkPad X1 Carbon 2nd".
pub fn machine_name() -> String {
    name_from(Path::new(DMI))
}

fn name_from(dmi: &Path) -> String {
    let field = |f: &str| std::fs::read_to_string(dmi.join(f)).ok().map(|v| v.split_whitespace().collect::<Vec<_>>().join(" "));
    let is_model = |v: &String| {
        let low = v.to_lowercase();
        v.chars().filter(|c| c.is_alphabetic()).count() >= 3 && !PLACEHOLDERS.iter().any(|p| low.starts_with(p))
    };
    // Only ThinkPads and the like put a model in the first two; others a family or a revision.
    let thinkpad = MODEL_FIELDS[..2].iter().filter_map(|f| field(f)).find(|v| v.starts_with("Think"));
    let model = thinkpad.or_else(|| field(MODEL_FIELDS[2])).filter(is_model).unwrap_or_else(|| "laptop".into());
    let mut name = format!("OLaSS {model}");
    while name.len() > MAX_NAME {
        name.pop();
    }
    name.trim_end().into()
}

/// The avahi service file of the laptop `id`. The first service is the one OpenDisplay's
/// senders list; `sec=1` tells them to use the other two, and nothing listens on its port.
pub fn services(id: &str, name: &str) -> String {
    let service = |kind: &str, port: u16, txt: &[String]| {
        let txt: String = txt.iter().map(|t| format!("<txt-record>{}</txt-record>", escape(t))).collect();
        format!("  <service><type>{kind}</type><port>{port}</port>{txt}</service>\n")
    };
    let id = format!("id={id}");
    let main = [id.clone(), format!("pv={PV}"), "sec=1".into()];
    [
        "<?xml version=\"1.0\" standalone='no'?>\n<!DOCTYPE service-group SYSTEM \"avahi-service.dtd\">\n<service-group>\n",
        &format!("  <name>{}</name>\n", escape(name)),
        &service(SERVICE_TYPE, BASE_PORT, &main),
        &service(TLS_SERVICE, BASE_PORT + TLS_PORT_OFFSET, std::slice::from_ref(&id)),
        &service(PAIR_SERVICE, BASE_PORT + PAIR_PORT_OFFSET, std::slice::from_ref(&id)),
        "</service-group>\n",
    ].concat()
}

fn escape(text: &str) -> String {
    let plain: String = text.chars().filter(|c| !c.is_control()).collect();
    plain.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] fn the_name_is_the_model() {
        let dir = std::env::temp_dir().join(format!("olass-dmi-{}", std::process::id()));
        let name = |fields: &[(&str, &str)]| {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir(&dir).unwrap();
            fields.iter().for_each(|(f, v)| std::fs::write(dir.join(f), v).unwrap());
            name_from(&dir)
        };
        assert_eq!(name(&[("product_name", "HP Pavilion dv6700 Notebook PC  \n"), ("product_version", "Rev 1\n"), ("product_family", "103C_5335KV\n")]), "OLaSS HP Pavilion dv6700 Notebook PC");
        assert_eq!(name(&[("product_name", "20A7CTO1WW\n"), ("product_version", "ThinkPad X1 Carbon 2nd\n")]), "OLaSS ThinkPad X1 Carbon 2nd");
        assert_eq!(name(&[("product_name", "To be filled by O.E.M.\n")]), "OLaSS laptop");
        assert_eq!(name(&[]), "OLaSS laptop");
        assert!(name(&[("product_name", &"è".repeat(90))]).len() <= MAX_NAME);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test] fn the_service_file_names_the_three_services() {
        let xml = services("ID-1", "A <b> & c");
        for part in ["<name>A &lt;b&gt; &amp; c</name>", "<type>_opensidecar._tcp</type><port>9000</port>", "<txt-record>sec=1</txt-record>",
                     "<type>_od-tls._tcp</type><port>9002</port><txt-record>id=ID-1</txt-record>", "<type>_od-pair._tcp</type><port>9003</port>"] {
            assert!(xml.contains(part), "{part} not in {xml}");
        }
    }
}
