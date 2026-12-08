//! Node RPC for the Silt order book: `orderbook_book`, `orderbook_offer`,
//! `orderbook_offersOf` and `orderbook_lastPrice`. Results are JSON. Prices are rationals
//! `{ "n", "d" }` meaning SILT rao per alpha rao; amounts are rao (u64).

use std::sync::Arc;

use jsonrpsee::{
    core::RpcResult,
    proc_macros::rpc,
    types::{ErrorObjectOwned, error::ErrorObject},
};
use serde::{Deserialize, Serialize};
use sp_api::ProvideRuntimeApi;
use sp_blockchain::HeaderBackend;
use sp_runtime::{AccountId32, traits::Block as BlockT};
use subtensor_runtime_common::NetUid;

pub use silt_orderbook_runtime_api::{
    BookDepth, Offer, OrderBookRuntimeApi, Price, PriceLevel, Side,
};

/// Levels per side when `depth` is not given.
pub const DEFAULT_DEPTH: u32 = 20;
/// The most levels per side one request may ask for.
pub const MAX_DEPTH: u32 = 1_000;

/// A price: `n / d` SILT rao per alpha rao.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RpcPrice {
    pub n: u32,
    pub d: u32,
}

impl From<Price> for RpcPrice {
    fn from(price: Price) -> Self {
        Self {
            n: price.n,
            d: price.d,
        }
    }
}

/// One aggregated price level.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RpcLevel {
    pub price: RpcPrice,
    /// Summed escrow: SILT rao on the bid side, alpha rao on the ask side.
    pub amount: u64,
    /// Number of offers at this price.
    pub offers: u32,
}

/// Both sides of a market, best first.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RpcBook {
    pub netuid: NetUid,
    /// Buy offers, highest price first (amounts in SILT rao).
    pub bids: Vec<RpcLevel>,
    /// Sell offers, lowest price first (amounts in alpha rao).
    pub asks: Vec<RpcLevel>,
}

/// An open offer.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcOffer {
    pub id: u64,
    pub owner: AccountId32,
    pub netuid: NetUid,
    /// `"buy"` (spends SILT for alpha) or `"sell"` (sells alpha for SILT).
    pub side: String,
    /// What is left in escrow: SILT rao for a buy, alpha rao for a sell.
    pub amount: u64,
    pub price: RpcPrice,
    /// Buy offers: the hotkey bought alpha is staked to.
    pub stake_to: Option<AccountId32>,
    /// The refundable deposit held for the offer, SILT rao.
    pub deposit: u64,
}

fn side_name(side: Side) -> String {
    match side {
        Side::Buy => "buy".into(),
        Side::Sell => "sell".into(),
    }
}

impl From<Offer<AccountId32>> for RpcOffer {
    fn from(offer: Offer<AccountId32>) -> Self {
        Self {
            id: offer.id,
            owner: offer.owner,
            netuid: offer.netuid,
            side: side_name(offer.side),
            amount: offer.amount,
            price: offer.price.into(),
            stake_to: offer.stake_to,
            deposit: offer.deposit.into(),
        }
    }
}

fn levels(levels: Vec<PriceLevel>) -> Vec<RpcLevel> {
    levels
        .into_iter()
        .map(|level| RpcLevel {
            price: level.price.into(),
            amount: level.amount,
            offers: level.offers,
        })
        .collect()
}

#[rpc(client, server)]
pub trait OrderBookApi<BlockHash> {
    /// Both sides of `netuid`'s book, aggregated by price, `depth` levels per side
    /// (default 20, at most 1000).
    #[method(name = "orderbook_book")]
    fn book(&self, netuid: NetUid, depth: Option<u32>, at: Option<BlockHash>)
    -> RpcResult<RpcBook>;

    /// An open offer by id, or `null`.
    #[method(name = "orderbook_offer")]
    fn offer(&self, offer_id: u64, at: Option<BlockHash>) -> RpcResult<Option<RpcOffer>>;

    /// Every open offer of `account`.
    #[method(name = "orderbook_offersOf")]
    fn offers_of(&self, account: AccountId32, at: Option<BlockHash>) -> RpcResult<Vec<RpcOffer>>;

    /// The price of the last trade on `netuid`, or `null` if it never traded.
    #[method(name = "orderbook_lastPrice")]
    fn last_price(&self, netuid: NetUid, at: Option<BlockHash>) -> RpcResult<Option<RpcPrice>>;
}

fn runtime_error(what: &str, e: impl std::fmt::Debug) -> ErrorObjectOwned {
    ErrorObject::owned(1, format!("Unable to get {what}: {e:?}"), None::<()>)
}

/// Order-book RPC implementation.
pub struct OrderBook<C, Block> {
    client: Arc<C>,
    _marker: std::marker::PhantomData<Block>,
}

impl<C, Block> OrderBook<C, Block> {
    /// Create a new handler with the given client.
    pub fn new(client: Arc<C>) -> Self {
        Self {
            client,
            _marker: Default::default(),
        }
    }
}

impl<C, Block> OrderBookApiServer<<Block as BlockT>::Hash> for OrderBook<C, Block>
where
    Block: BlockT,
    C: ProvideRuntimeApi<Block> + HeaderBackend<Block> + Send + Sync + 'static,
    C::Api: OrderBookRuntimeApi<Block, AccountId32>,
{
    fn book(
        &self,
        netuid: NetUid,
        depth: Option<u32>,
        at: Option<<Block as BlockT>::Hash>,
    ) -> RpcResult<RpcBook> {
        let at = at.unwrap_or_else(|| self.client.info().best_hash);
        let depth = depth.unwrap_or(DEFAULT_DEPTH).min(MAX_DEPTH);
        let book = self
            .client
            .runtime_api()
            .book(at, netuid, depth)
            .map_err(|e| runtime_error("order book", e))?;
        Ok(RpcBook {
            netuid,
            bids: levels(book.bids),
            asks: levels(book.asks),
        })
    }

    fn offer(
        &self,
        offer_id: u64,
        at: Option<<Block as BlockT>::Hash>,
    ) -> RpcResult<Option<RpcOffer>> {
        let at = at.unwrap_or_else(|| self.client.info().best_hash);
        self.client
            .runtime_api()
            .offer(at, offer_id)
            .map(|offer| offer.map(Into::into))
            .map_err(|e| runtime_error("offer", e))
    }

    fn offers_of(
        &self,
        account: AccountId32,
        at: Option<<Block as BlockT>::Hash>,
    ) -> RpcResult<Vec<RpcOffer>> {
        let at = at.unwrap_or_else(|| self.client.info().best_hash);
        self.client
            .runtime_api()
            .offers_of(at, account)
            .map(|offers| offers.into_iter().map(Into::into).collect())
            .map_err(|e| runtime_error("offers", e))
    }

    fn last_price(
        &self,
        netuid: NetUid,
        at: Option<<Block as BlockT>::Hash>,
    ) -> RpcResult<Option<RpcPrice>> {
        let at = at.unwrap_or_else(|| self.client.info().best_hash);
        self.client
            .runtime_api()
            .last_price(at, netuid)
            .map(|price| price.map(Into::into))
            .map_err(|e| runtime_error("last price", e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use subtensor_runtime_common::TaoBalance;

    #[test]
    fn offer_serializes_for_humans_and_agents() {
        let offer = Offer {
            id: 7,
            owner: AccountId32::new([1; 32]),
            netuid: NetUid::from(3),
            side: Side::Buy,
            amount: 500,
            price: Price { n: 3, d: 2 },
            stake_to: None,
            deposit: TaoBalance::from(100),
            seq: 7,
        };
        let json = serde_json::to_value(RpcOffer::from(offer)).expect("serializes");
        assert_eq!(json["side"], "buy");
        assert_eq!(json["price"]["n"], 3);
        assert_eq!(json["stakeTo"], serde_json::Value::Null);
        assert_eq!(json["netuid"], 3);
        assert!(json["owner"].is_string());
    }
}
