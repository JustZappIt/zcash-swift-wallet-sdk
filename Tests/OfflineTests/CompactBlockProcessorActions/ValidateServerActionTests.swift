//
//  ValidateServerActionTests.swift
//
//
//  Created by Lukáš Korba on 16.05.2023.
//

import XCTest
@testable import TestUtils
@testable import ZcashLightClientKit

final class ValidateServerActionTests: ZcashTestCase {
    var underlyingChainName = ""
    var underlyingNetworkType = NetworkType.testnet
    var underlyingNetwork: ZcashNetwork?
    var underlyingSaplingActivationHeight: BlockHeight?
    var underlyingConsensusBranchID = ""
    var underlyingBlockHeight = 2
    var underlyingLocalBranchID: ConsensusBranchID = -1026109260
    var underlyingIronwoodTree = ""

    override func setUp() {
        super.setUp()

        underlyingChainName = "test"
        underlyingNetworkType = .testnet
        underlyingNetwork = nil
        underlyingSaplingActivationHeight = nil
        underlyingConsensusBranchID = "c2d6d0b4"
        underlyingBlockHeight = 2
        underlyingLocalBranchID = -1026109260
        underlyingIronwoodTree = ""
    }

    func testValidateServerAction_NextAction() async throws {
        let validateServerAction = setupAction()

        do {
            let context = ActionContextMock.default()
            let nextContext = try await validateServerAction.run(with: context) { _ in }

            let acResult = nextContext.checkStateIs(.fetchUTXO)
            XCTAssertTrue(acResult == .true, "Check of state failed with '\(acResult)'")
        } catch {
            XCTFail("testValidateServerAction_NextAction is not expected to fail. \(error)")
        }
    }

    func testValidateServerAction_ChainNameError() async throws {
        underlyingChainName = "invalid"

        let validateServerAction = setupAction()

        do {
            _ = try await validateServerAction.run(with: ActionContextMock()) { _ in }
            XCTFail("testValidateServerAction_ChainNameError is expected to fail.")
        } catch ZcashError.compactBlockProcessorChainName(let chainName) {
            XCTAssertEqual(chainName, "invalid")
        } catch {
            XCTFail("""
            testValidateServerAction_ChainNameError is expected to fail but error \(error) doesn't match \
            ZcashError.compactBlockProcessorChainName
            """)
        }
    }

    func testValidateServerAction_NetworkMatchError() async throws {
        underlyingNetworkType = .mainnet

        let validateServerAction = setupAction()

        do {
            _ = try await validateServerAction.run(with: ActionContextMock()) { _ in }
            XCTFail("testValidateServerAction_NetworkMatchError is expected to fail.")
        } catch let ZcashError.compactBlockProcessorNetworkMismatch(expected, found) {
            XCTAssertEqual(expected, .mainnet)
            XCTAssertEqual(found, .testnet)
        } catch {
            XCTFail("""
            testValidateServerAction_NetworkMatchError is expected to fail but error \(error) doesn't match \
            ZcashError.compactBlockProcessorNetworkMismatch
            """)
        }
    }

    func testValidateServerAction_SaplingActivationError() async throws {
        underlyingSaplingActivationHeight = 1

        let validateServerAction = setupAction()

        do {
            _ = try await validateServerAction.run(with: ActionContextMock()) { _ in }
            XCTFail("testValidateServerAction_SaplingActivationError is expected to fail.")
        } catch let ZcashError.compactBlockProcessorSaplingActivationMismatch(expected, found) {
            XCTAssertEqual(expected, 280_000)
            XCTAssertEqual(found, 1)
        } catch {
            XCTFail("""
            testValidateServerAction_SaplingActivationError is expected to fail but error \(error) doesn't match \
            ZcashError.compactBlockProcessorSaplingActivationMismatch
            """)
        }
    }

    func testValidateServerAction_ConsensusBranchIDError_InvalidRemoteBranch() async throws {
        underlyingConsensusBranchID = "1 1"

        let validateServerAction = setupAction()

        do {
            _ = try await validateServerAction.run(with: ActionContextMock()) { _ in }
            XCTFail("testValidateServerAction_ConsensusBranchIDError_InvalidRemoteBranch is expected to fail.")
        } catch ZcashError.compactBlockProcessorConsensusBranchID {
        } catch {
            XCTFail("""
            testValidateServerAction_ConsensusBranchIDError_InvalidRemoteBranch is expected to fail but error \(error) doesn't match \
            ZcashError.compactBlockProcessorConsensusBranchID
            """)
        }
    }

    func testValidateServerAction_ConsensusBranchIDError_ValidRemoteBranch() async throws {
        underlyingConsensusBranchID = "1"

        let validateServerAction = setupAction()

        do {
            _ = try await validateServerAction.run(with: ActionContextMock()) { _ in }
            XCTFail("testValidateServerAction_ConsensusBranchIDError_ValidRemoteBranch is expected to fail.")
        } catch let ZcashError.compactBlockProcessorWrongConsensusBranchId(expected, found) {
            XCTAssertEqual(expected, -1026109260)
            XCTAssertEqual(found, 1)
        } catch {
            XCTFail("""
            testValidateServerAction_ConsensusBranchIDError_ValidRemoteBranch is expected to fail but error \(error) doesn't match \
            ZcashError.compactBlockProcessorWrongConsensusBranchId
            """)
        }
    }

    func testValidateServerAction_CustomNetworkAcceptsMismatchedChainAndBranch() async throws {
        // A regtest custom network syncing against a modified-mainnet Ironwood backend: the backend
        // reports chainName "main" and a nonstandard branch id, but the Sapling activation matches.
        underlyingNetwork = ZcashNetworkBuilder.regtest(
            activationHeights: NetworkActivationHeights(sapling: 1, nu5: 1, nu6: 1, nu6_3: 5000)
        )
        underlyingChainName = "main"
        underlyingConsensusBranchID = "ffffffff"
        underlyingSaplingActivationHeight = nil

        let validateServerAction = setupAction()

        do {
            let context = ActionContextMock.default()
            let nextContext = try await validateServerAction.run(with: context) { _ in }

            let acResult = nextContext.checkStateIs(.fetchUTXO)
            XCTAssertTrue(acResult == .true, "Custom network should pass server validation, got '\(acResult)'")
        } catch {
            XCTFail("Custom network is not expected to fail server validation. \(error)")
        }
    }

    func testValidateServerAction_CustomNetworkStillChecksSaplingActivation() async throws {
        // Even for a custom network, a wrong Sapling-activation height (e.g. a real mainnet server)
        // must still be rejected.
        underlyingNetwork = ZcashNetworkBuilder.regtest(
            activationHeights: NetworkActivationHeights(sapling: 1, nu6_3: 5000)
        )
        underlyingChainName = "main"
        underlyingConsensusBranchID = "ffffffff"
        underlyingSaplingActivationHeight = 419_200

        let validateServerAction = setupAction()

        do {
            _ = try await validateServerAction.run(with: ActionContextMock()) { _ in }
            XCTFail("Custom network with mismatched Sapling activation is expected to fail.")
        } catch let ZcashError.compactBlockProcessorSaplingActivationMismatch(expected, found) {
            XCTAssertEqual(expected, 1)
            XCTAssertEqual(found, 419_200)
        } catch {
            XCTFail("""
            testValidateServerAction_CustomNetworkStillChecksSaplingActivation is expected to fail but error \(error) doesn't match \
            ZcashError.compactBlockProcessorSaplingActivationMismatch
            """)
        }
    }

    func testValidateServerAction_AcceptsAnNU7Server() async throws {
        setUpMainnetServer(at: 3_543_405, branchID: "77190ad9", ironwoodTree: "000000")

        let nextContext = try await setupAction().run(with: ActionContextMock.default()) { _ in }

        XCTAssertTrue(nextContext.checkStateIs(.fetchUTXO) == .true)
    }

    func testValidateServerAction_RejectsAServerThatMissedNU7() async throws {
        setUpMainnetServer(at: 3_543_405, branchID: "37a5165b", ironwoodTree: "000000")

        do {
            _ = try await setupAction().run(with: ActionContextMock()) { _ in }
            XCTFail("A server still on the NU6.3 branch is expected to be rejected.")
        } catch let ZcashError.compactBlockProcessorWrongConsensusBranchId(expected, found) {
            XCTAssertEqual(expected, ZcashSDK.nu7ConsensusBranchID)
            XCTAssertEqual(found, ZcashSDK.nu63ConsensusBranchID)
        }
    }

    /// The Ironwood probe outlives the branch ID of the upgrade that introduced the pool.
    func testValidateServerAction_RejectsAnNU7ServerWithoutIronwoodData() async throws {
        setUpMainnetServer(at: 3_543_405, branchID: "77190ad9", ironwoodTree: "")

        do {
            _ = try await setupAction().run(with: ActionContextMock()) { _ in }
            XCTFail("A server that serves no Ironwood tree state is expected to be rejected.")
        } catch ZcashError.compactBlockProcessorServerMissingIronwoodSupport {
        }
    }

    private func setUpMainnetServer(at height: BlockHeight, branchID: String, ironwoodTree: String) {
        underlyingChainName = "main"
        underlyingNetworkType = .mainnet
        underlyingConsensusBranchID = branchID
        underlyingBlockHeight = height
        underlyingLocalBranchID = ZcashSDK.nu7ConsensusBranchID
        underlyingIronwoodTree = ironwoodTree
    }

    private func setupAction() -> ValidateServerAction {
        let network = underlyingNetwork ?? ZcashNetworkBuilder.network(for: underlyingNetworkType)
        let config: CompactBlockProcessor.Configuration = .standard(
            for: network, walletBirthday: 0
        )

        let rustBackendMock = ZcashRustBackendWeldingMock()
        rustBackendMock.consensusBranchIdForHeightClosure = { [underlyingBlockHeight, underlyingLocalBranchID] height in
            XCTAssertEqual(height, Int32(underlyingBlockHeight), "")
            return underlyingLocalBranchID
        }

        let lightWalletdInfoMock = LightWalletdInfoMock()
        lightWalletdInfoMock.underlyingConsensusBranchID = underlyingConsensusBranchID
        lightWalletdInfoMock.underlyingSaplingActivationHeight = UInt64(underlyingSaplingActivationHeight ?? config.saplingActivation)
        lightWalletdInfoMock.underlyingBlockHeight = UInt64(underlyingBlockHeight)
        lightWalletdInfoMock.underlyingChainName = underlyingChainName

        let serviceMock = LightWalletServiceMock()
        serviceMock.getInfoModeReturnValue = lightWalletdInfoMock
        var treeState = TreeState()
        treeState.ironwoodTree = underlyingIronwoodTree
        serviceMock.getTreeStateModeReturnValue = treeState

        mockContainer.mock(type: ZcashRustBackendWelding.self, isSingleton: true) { _ in rustBackendMock }
        mockContainer.mock(type: LightWalletService.self, isSingleton: true) { _ in serviceMock }
        mockContainer.mock(type: SDKFlags.self, isSingleton: true) { _ in SDKFlags(torEnabled: false, exchangeRateEnabled: false) }

        return ValidateServerAction(
            container: mockContainer,
            configProvider: CompactBlockProcessor.ConfigProvider(config: config)
        )
    }
}
