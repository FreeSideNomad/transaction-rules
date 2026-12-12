#[path = "../tests/common/deposit.rs"]
mod deposit;
fn main() {
    println!(
        "{}",
        serde_json::to_string_pretty(&deposit::deposit_product()).unwrap()
    );
}
