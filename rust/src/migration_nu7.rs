//! What NU7 (ZIP 259) does to a pool migration.
//!
//! A migration signs every one of its transactions when it is committed, and a signature commits
//! to the consensus branch in effect then. No block from NU7 activation on can include a
//! transaction signed before it. The engine does not know that: it would go on proving such a
//! transaction and offering it for broadcast until it expires, weeks away, and serving one for
//! broadcast records its inputs as spent in the wallet for just as long.
//!
//! NU7 is past on both public networks, so there is no approaching activation to prepare for here:
//! a run that still holds such a transaction goes back to be re-planned, and a wallet that has not
//! synced past activation signs nothing new.

use anyhow::anyhow;
use zcash_client_backend::data_api::WalletRead;
use zcash_pool_migration::engine::{MigrationState, MigrationTransaction, MigrationTxState};
use zcash_protocol::consensus::{BlockHeight, BranchId, NetworkUpgrade, Parameters};

use crate::NetworkParams;
use crate::migration_engine::MigrationWallet;

/// The wallet state the NU7 questions below are answered from.
pub(crate) struct Nu7Guard {
    network: NetworkParams,
    /// The wallet's chain tip, if it has one.
    tip: Option<BlockHeight>,
    /// The height up to which the wallet has scanned every block.
    fully_scanned: Option<BlockHeight>,
}

impl Nu7Guard {
    pub(crate) fn of(wallet: &MigrationWallet) -> anyhow::Result<Self> {
        Ok(Nu7Guard {
            network: *wallet.params(),
            tip: wallet
                .chain_height()
                .map_err(|e| anyhow!("chain height lookup failed: {e}"))?,
            fully_scanned: wallet
                .block_fully_scanned()
                .map_err(|e| anyhow!("fully-scanned height lookup failed: {e}"))?
                .map(|metadata| metadata.block_height()),
        })
    }

    fn activation(&self) -> Option<BlockHeight> {
        self.network.activation_height(NetworkUpgrade::Nu7)
    }

    /// The activation height, if the chain has reached it. On the public networks it has, whatever
    /// the wallet's own tip says: a wallet below activation there is behind the chain.
    fn passed_activation(&self) -> Option<BlockHeight> {
        self.activation().filter(|activation| {
            matches!(self.network, NetworkParams::Standard(_))
                || self.next_block_reaches(*activation)
        })
    }

    /// Whether the block after the wallet's tip is at or past `height`.
    fn next_block_reaches(&self, height: BlockHeight) -> bool {
        self.tip.is_some_and(|tip| tip + 1 >= height)
    }

    /// Whether the wallet has yet to learn that the chain is past activation. Anything it signed
    /// now would be signed for a branch that no block uses any more.
    pub(crate) fn is_behind_activation(&self) -> bool {
        self.passed_activation()
            .is_some_and(|activation| !self.next_block_reaches(activation))
    }

    /// Whether `tx` was signed for a branch that ended by NU7 activation. A PCZT that does not
    /// parse is left to the engine.
    fn signed_before(&self, tx: &MigrationTransaction, activation: BlockHeight) -> bool {
        match pczt::Pczt::parse(tx.pczt()) {
            Ok(pczt) => BranchId::try_from(*pczt.global().consensus_branch_id())
                .ok()
                .and_then(|branch| branch.height_bounds(&self.network))
                .and_then(|(_, end)| end)
                .is_some_and(|end| end <= activation),
            Err(e) => {
                tracing::warn!(
                    "NU7 guard: unreadable PCZT for migration transaction {}: {:?}",
                    u32::from(tx.id()),
                    e
                );
                false
            }
        }
    }

    /// Whether no block can include `tx` any more because it was signed before NU7. One that mined
    /// before activation is done, and one the engine has already given up on is its to report.
    pub(crate) fn is_dead(&self, tx: &MigrationTransaction) -> bool {
        self.passed_activation().is_some_and(|activation| {
            !matches!(tx.state(), MigrationTxState::Mined { .. })
                && tx.unsatisfiable().is_none()
                && self.signed_before(tx, activation)
        })
    }

    /// Whether a live run holds a transaction that [`Self::is_dead`].
    pub(crate) fn is_stranded(&self, state: &MigrationState) -> bool {
        !state.is_terminal() && state.transactions().iter().any(|tx| self.is_dead(tx))
    }

    /// Whether the wallet has scanned every block before activation, so that a transaction signed
    /// before NU7 that it has not seen mined never was.
    pub(crate) fn has_scanned_to_activation(&self) -> bool {
        self.activation()
            .zip(self.fully_scanned)
            .is_some_and(|(activation, scanned)| scanned + 1 >= activation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zcash_pool_migration::denomination::DenominationPlan;
    use zcash_pool_migration::engine::{MigrationStatus, MigrationTransferId, MigrationTxKind};
    use zcash_pool_migration::preparation::PreparationPlan;
    use zcash_pool_migration::satisfiability::{ReplanThreshold, UnsatisfiableKind};
    use zcash_pool_migration::scheduling::AnchorBucketInterval;
    use zcash_protocol::TxId;
    use zcash_protocol::consensus::{Network, NetworkType};
    use zcash_protocol::local_consensus::LocalNetwork;
    use zcash_protocol::value::Zatoshis;

    fn activation(network: Network) -> u32 {
        u32::from(
            network
                .activation_height(NetworkUpgrade::Nu7)
                .expect("NU7 is scheduled on both public networks"),
        )
    }

    fn guard(network: Network, tip: Option<u32>, fully_scanned: Option<u32>) -> Nu7Guard {
        Nu7Guard {
            network: NetworkParams::Standard(network),
            tip: tip.map(BlockHeight::from_u32),
            fully_scanned: fully_scanned.map(BlockHeight::from_u32),
        }
    }

    /// A transfer whose PCZT was built for the branch in effect at `signed_at`.
    fn transfer<P: Parameters>(
        network: &P,
        signed_at: u32,
        id: u32,
        state: MigrationTxState,
    ) -> MigrationTransaction {
        let branch = BranchId::for_height(network, BlockHeight::from_u32(signed_at));
        let pczt =
            pczt::roles::creator::Creator::new(u32::from(branch), signed_at + 100, 1, None, None)
                .expect("supported branch")
                .build()
                .expect("empty PCZT")
                .serialize()
                .expect("serializable PCZT");
        transfer_with_pczt(pczt, signed_at, id, state, None)
    }

    fn transfer_with_pczt(
        pczt: Vec<u8>,
        signed_at: u32,
        id: u32,
        state: MigrationTxState,
        unsatisfiable: Option<(BlockHeight, UnsatisfiableKind)>,
    ) -> MigrationTransaction {
        MigrationTransaction::from_parts(
            MigrationTransferId::new(id),
            MigrationTxKind::Transfer {
                crossing: id as usize,
            },
            pczt,
            vec![],
            BlockHeight::from_u32(signed_at + 10),
            BlockHeight::from_u32(signed_at + 100),
            None,
            TxId::from_bytes([id as u8; 32]),
            state,
            None,
            unsatisfiable,
            vec![[id as u8; 32]],
            None,
        )
    }

    fn run(status: MigrationStatus, transactions: Vec<MigrationTransaction>) -> MigrationState {
        let zat = Zatoshis::const_from_u64;
        MigrationState::from_parts(
            status,
            DenominationPlan::from_stored_parts(
                vec![zat(100_000_000)],
                zat(10_000),
                None,
                zat(20_000),
                zat(1_000_000_000),
                zat(999_000_000),
            )
            .expect("valid denominations"),
            PreparationPlan::from_parts(Vec::new(), Vec::new()),
            transactions,
            AnchorBucketInterval::ZIP_318,
            ReplanThreshold::DEFAULT,
        )
    }

    #[test]
    fn the_public_networks_are_past_nu7() {
        // A change to either height is a change to the assumption this module rests on.
        assert_eq!(activation(Network::MainNetwork), 3_543_405);
        assert_eq!(activation(Network::TestNetwork), 4_465_026);
    }

    #[test]
    fn a_transaction_signed_before_nu7_is_dead_wherever_the_wallet_has_synced_to() {
        for network in [Network::MainNetwork, Network::TestNetwork] {
            let a = activation(network);
            let before = transfer(&network, a - 1, 1, MigrationTxState::Signed);
            let after = transfer(&network, a, 2, MigrationTxState::Signed);
            for tip in [None, Some(a - 100_000), Some(a - 1), Some(a + 100_000)] {
                let guard = guard(network, tip, None);
                assert!(guard.is_dead(&before), "{network:?} at {tip:?}");
                assert!(!guard.is_dead(&after), "{network:?} at {tip:?}");
            }
        }
    }

    #[test]
    fn every_unmined_state_of_an_older_transaction_is_dead() {
        let network = Network::MainNetwork;
        let a = activation(network);
        let guard = guard(network, Some(a + 9), Some(a + 9));
        let txid = TxId::from_bytes([9; 32]);
        for state in [
            MigrationTxState::AwaitingSignature,
            MigrationTxState::Signed,
            MigrationTxState::Proved,
            MigrationTxState::Broadcast { txid },
        ] {
            assert!(guard.is_dead(&transfer(&network, a - 1, 1, state)));
        }
        let mined = MigrationTxState::Mined {
            txid,
            height: BlockHeight::from_u32(a - 1),
        };
        assert!(!guard.is_dead(&transfer(&network, a - 1, 1, mined)));
    }

    #[test]
    fn the_engine_keeps_what_it_has_already_judged_or_cannot_read() {
        let network = Network::MainNetwork;
        let a = activation(network);
        let guard = guard(network, Some(a + 9), Some(a + 9));
        let pczt = transfer(&network, a - 1, 1, MigrationTxState::Signed)
            .pczt()
            .to_vec();
        let given_up = transfer_with_pczt(
            pczt,
            a - 1,
            1,
            MigrationTxState::Signed,
            Some((BlockHeight::from_u32(a), UnsatisfiableKind::InputsSpent)),
        );
        assert!(!guard.is_dead(&given_up));
        let unreadable = transfer_with_pczt(vec![0; 4], a - 1, 1, MigrationTxState::Signed, None);
        assert!(!guard.is_dead(&unreadable));
    }

    #[test]
    fn a_live_run_is_stranded_by_one_dead_transaction_and_a_finished_run_never_is() {
        let network = Network::MainNetwork;
        let a = activation(network);
        let guard = guard(network, Some(a + 9), Some(a + 9));
        let before = || transfer(&network, a - 1, 1, MigrationTxState::Proved);
        let after = || transfer(&network, a, 2, MigrationTxState::Signed);

        assert!(guard.is_stranded(&run(MigrationStatus::InProgress, vec![before(), after()])));
        assert!(!guard.is_stranded(&run(MigrationStatus::InProgress, vec![after()])));
        assert!(!guard.is_stranded(&run(MigrationStatus::Failed, vec![before()])));
        assert!(!guard.is_stranded(&run(MigrationStatus::Complete, vec![before()])));
    }

    #[test]
    fn a_wallet_below_activation_is_behind_and_settles_only_once_it_scans_there() {
        let network = Network::MainNetwork;
        let a = activation(network);
        assert!(guard(network, None, None).is_behind_activation());
        assert!(guard(network, Some(a - 2), Some(a - 2)).is_behind_activation());
        // The next block is the first NU7 one.
        assert!(!guard(network, Some(a - 1), Some(a - 2)).is_behind_activation());

        // The tip can be known long before the blocks up to activation are scanned.
        let tip = Some(a + 10_000);
        assert!(!guard(network, tip, None).has_scanned_to_activation());
        assert!(!guard(network, tip, Some(a - 2)).has_scanned_to_activation());
        assert!(guard(network, tip, Some(a - 1)).has_scanned_to_activation());
    }

    #[test]
    fn a_custom_network_follows_its_own_tip() {
        let local = |nu7| LocalNetwork {
            overwinter: Some(BlockHeight::from_u32(1)),
            sapling: Some(BlockHeight::from_u32(1)),
            blossom: Some(BlockHeight::from_u32(1)),
            heartwood: Some(BlockHeight::from_u32(1)),
            canopy: Some(BlockHeight::from_u32(1)),
            nu5: Some(BlockHeight::from_u32(1)),
            nu6: Some(BlockHeight::from_u32(1)),
            nu6_1: Some(BlockHeight::from_u32(1)),
            nu6_2: Some(BlockHeight::from_u32(1)),
            nu6_3: Some(BlockHeight::from_u32(2)),
            nu7,
            nu8: None,
        };
        let custom = |nu7, tip| Nu7Guard {
            network: NetworkParams::Custom {
                base: NetworkType::Regtest,
                local: local(nu7),
            },
            tip: Some(BlockHeight::from_u32(tip)),
            fully_scanned: Some(BlockHeight::from_u32(tip)),
        };
        let nu7 = Some(BlockHeight::from_u32(1_000));
        let tx = transfer(&local(nu7), 500, 1, MigrationTxState::Signed);

        assert!(!custom(nu7, 998).is_dead(&tx));
        assert!(custom(nu7, 999).is_dead(&tx));
        assert!(!custom(nu7, 998).is_behind_activation());

        // A network without NU7 has nothing to guard.
        assert!(!custom(None, 2_000).is_dead(&tx));
        assert!(!custom(None, 2_000).is_behind_activation());
        assert!(!custom(None, 2_000).has_scanned_to_activation());
    }
}
