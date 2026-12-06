use termfarm2_client::model::{CropDef, FarmHarvest, FarmView, MarketBuy, ModelError, PlotView};
use termfarm2_client::model::Command;
use termfarm2_client::runtime::protocol::{ScalarValue, StructuredValue};

const WHEAT_BYTES: [u8; 16] = [
    0x01, // presence: icon
    0x05, b'w', b'h', b'e', b'a', b't', //
    0x04, 0xF0, 0x9F, 0x8C, 0xBE, // icon
    0xAC, 0x02, // grow_time = 300
    0x05, // base_buy_price
    0x08, // base_sell_price
];

fn wheat() -> CropDef {
    CropDef {
        id: "wheat".into(),
        icon: Some("🌾".into()),
        grow_time: 300,
        base_buy_price: 5,
        base_sell_price: 8,
    }
}

fn blob(bytes: &[u8]) -> StructuredValue {
    StructuredValue::from_scalar(ScalarValue::BytesVal(bytes.to_vec()))
}

#[test]
fn record_encodes_as_tightly_packed_fields_in_one_bytes_node() {
    let value = wheat().to_structured_value();
    assert_eq!(value, blob(&WHEAT_BYTES));
    assert_eq!(CropDef::decode(&value).unwrap(), wheat());
}

#[test]
fn nested_lists_options_and_signed_values_round_trip() {
    let view = FarmView {
        tick: 99,
        coins: 150,
        market_trend: -0.25,
        market_trend_percent: i32::MIN,
        action_message: "ok".into(),
        plots: vec![
            PlotView { index: 0, is_ready: true, crop_id: Some("wheat".into()), planted_at: Some(1), ..PlotView::default() },
            PlotView { index: 1, is_empty: true, ..PlotView::default() },
        ],
        ..FarmView::default()
    };
    assert_eq!(FarmView::decode(&view.to_structured_value()).unwrap(), view);
}

#[test]
fn record_with_only_optional_fields_is_empty_when_nothing_is_set() {
    assert!(FarmHarvest { plot_index: None }.to_structured_value().is_empty());
    assert_eq!(FarmHarvest::decode(&StructuredValue::empty()).unwrap(), FarmHarvest { plot_index: None });
    let with_index = FarmHarvest { plot_index: Some(7) }.to_structured_value();
    assert_eq!(FarmHarvest::decode(&with_index).unwrap().plot_index, Some(7));
}

#[test]
fn variant_payload_round_trips_through_the_kind_string() {
    let command = Command::MarketBuy(MarketBuy { seed_id: "wheat".into(), amount: Some(3) });
    assert_eq!(command.kind(), "market.buy");
    assert_eq!(Command::decode(command.kind(), &command.payload()).unwrap(), command);
    assert_eq!(
        Command::decode("nope.nope", &StructuredValue::empty()),
        Err(ModelError::UnknownKind("nope.nope".into()))
    );
}

#[test]
fn malformed_bytes_are_rejected() {
    assert!(CropDef::decode(&blob(&WHEAT_BYTES)).is_ok());

    // Truncated, trailing bytes, a non-minimal varint, invalid UTF-8 and an out-of-range u32.
    assert!(CropDef::decode(&blob(&WHEAT_BYTES[..15])).is_err());
    let mut trailing = WHEAT_BYTES.to_vec();
    trailing.push(0);
    assert!(matches!(CropDef::decode(&blob(&trailing)), Err(ModelError::InvalidPayload { .. })));

    let mut non_minimal = WHEAT_BYTES.to_vec();
    *non_minimal.last_mut().unwrap() = 0x88;
    non_minimal.push(0);
    assert!(CropDef::decode(&blob(&non_minimal)).is_err());

    let mut bad_utf8 = WHEAT_BYTES;
    bad_utf8[8] = 0xFF;
    assert!(CropDef::decode(&blob(&bad_utf8)).is_err());

    let mut overflow = WHEAT_BYTES[..14].to_vec();
    overflow.extend([0xFF, 0xFF, 0xFF, 0xFF, 0x1F, 0x08]);
    assert_eq!(
        CropDef::decode(&blob(&overflow)),
        Err(ModelError::InvalidField { type_name: "crop-def", field: "base_buy_price" })
    );

    assert!(CropDef::decode(&StructuredValue::from_scalar(ScalarValue::U32Val(1))).is_err());
}
