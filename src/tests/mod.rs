#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use litesvm::LiteSVM;
    use litesvm_token::{
        spl_token::{self},
        CreateAssociatedTokenAccount, CreateMint, MintTo,
    };
    use solana_instruction::{AccountMeta, Instruction};
    use solana_keypair::Keypair;
    use solana_message::Message;
    use solana_native_token::LAMPORTS_PER_SOL;
    use solana_pubkey::Pubkey;
    use solana_signer::Signer;
    use solana_transaction::Transaction;

    const TOKEN_PROGRAM_ID: Pubkey = spl_token::ID;

    fn program_id() -> Pubkey {
        Pubkey::from(crate::ID)
    }

    fn so_path() -> PathBuf {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        for subdir in &["sbpf-solana-solana", "sbf-solana-solana"] {
            let p = manifest_dir
                .join("target")
                .join(subdir)
                .join("release/escrow.so");
            if p.exists() {
                return p;
            }
        }
        manifest_dir.join("target/deploy/escrow.so")
    }

    fn setup() -> (LiteSVM, Keypair) {
        let mut svm = LiteSVM::new();
        let payer = Keypair::new();
        svm.airdrop(&payer.pubkey(), 10 * LAMPORTS_PER_SOL)
            .expect("Airdrop failed");

        let program_data = std::fs::read(so_path())
            .expect("Failed to read escrow.so — run `cargo build-sbf` first");
        svm.add_program(program_id(), &program_data)
            .expect("Failed to add program");

        (svm, payer)
    }

    fn escrow_pda(maker: &Pubkey) -> (Pubkey, u8) {
        Pubkey::find_program_address(&[b"escrow", maker.as_ref()], &program_id())
    }

    fn ata_program() -> Pubkey {
        "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL"
            .parse()
            .unwrap()
    }

    fn system_program() -> Pubkey {
        solana_sdk_ids::system_program::ID
    }

    struct EscrowSetup {
        svm: LiteSVM,
        maker: Keypair,
        mint_a: Pubkey,
        mint_b: Pubkey,
        maker_ata_a: Pubkey,
        escrow: Pubkey,
        _escrow_bump: u8,
        vault: Pubkey,
        amount_to_receive: u64,
        amount_to_give: u64,
    }

    fn setup_make(amount_to_receive: u64, amount_to_give: u64, mint_amount: u64) -> EscrowSetup {
        setup_make_with_discriminator(0, amount_to_receive, amount_to_give, mint_amount)
    }

    fn setup_make_v2(amount_to_receive: u64, amount_to_give: u64, mint_amount: u64) -> EscrowSetup {
        setup_make_with_discriminator(3, amount_to_receive, amount_to_give, mint_amount)
    }

    fn setup_make_with_discriminator(
        discriminator: u8,
        amount_to_receive: u64,
        amount_to_give: u64,
        mint_amount: u64,
    ) -> EscrowSetup {
        let (mut svm, maker) = setup();

        let mint_a = CreateMint::new(&mut svm, &maker)
            .decimals(6)
            .authority(&maker.pubkey())
            .send()
            .unwrap();

        let mint_b = CreateMint::new(&mut svm, &maker)
            .decimals(6)
            .authority(&maker.pubkey())
            .send()
            .unwrap();

        let maker_ata_a = CreateAssociatedTokenAccount::new(&mut svm, &maker, &mint_a)
            .owner(&maker.pubkey())
            .send()
            .unwrap();

        MintTo::new(&mut svm, &maker, &mint_a, &maker_ata_a, mint_amount)
            .send()
            .unwrap();

        let (escrow, escrow_bump) = escrow_pda(&maker.pubkey());
        let vault = spl_associated_token_account::get_associated_token_address(&escrow, &mint_a);

        let make_data = [
            vec![discriminator],
            vec![escrow_bump],
            amount_to_receive.to_le_bytes().to_vec(),
            amount_to_give.to_le_bytes().to_vec(),
        ]
        .concat();

        let ix = Instruction {
            program_id: program_id(),
            accounts: vec![
                AccountMeta::new(maker.pubkey(), true),
                AccountMeta::new(mint_a, false),
                AccountMeta::new(mint_b, false),
                AccountMeta::new(escrow, false),
                AccountMeta::new(maker_ata_a, false),
                AccountMeta::new(vault, false),
                AccountMeta::new_readonly(system_program(), false),
                AccountMeta::new_readonly(TOKEN_PROGRAM_ID, false),
                AccountMeta::new_readonly(ata_program(), false),
            ],
            data: make_data,
        };

        let msg = Message::new(&[ix], Some(&maker.pubkey()));
        let blockhash = svm.latest_blockhash();
        let tx = Transaction::new(&[&maker], msg, blockhash);
        let meta = svm.send_transaction(tx).expect("Make instruction failed");
        println!("Make CU: {}", meta.compute_units_consumed);

        EscrowSetup {
            svm,
            maker,
            mint_a,
            mint_b,
            maker_ata_a,
            escrow,
            _escrow_bump: escrow_bump,
            vault,
            amount_to_receive,
            amount_to_give,
        }
    }

    fn read_token_balance(svm: &LiteSVM, ata: &Pubkey) -> u64 {
        let account = svm.get_account(ata).expect("token account not found");
        let bytes: [u8; 8] = account.data[64..72].try_into().unwrap();
        u64::from_le_bytes(bytes)
    }

    #[test]
    fn test_make() {
        let s = setup_make(100_000_000, 500_000_000, 1_000_000_000);

        let escrow_account = s.svm.get_account(&s.escrow).expect("escrow not found");
        assert_eq!(escrow_account.owner, program_id());
        assert_eq!(escrow_account.data.len(), 113);

        let vault_balance = read_token_balance(&s.svm, &s.vault);
        assert_eq!(vault_balance, s.amount_to_give);

        let maker_balance = read_token_balance(&s.svm, &s.maker_ata_a);
        assert_eq!(maker_balance, 1_000_000_000 - s.amount_to_give);

        println!("test_make passed");
    }

    #[test]
    fn test_take() {
        let mut s = setup_make(100_000_000, 500_000_000, 1_000_000_000);

        let taker = Keypair::new();
        s.svm
            .airdrop(&taker.pubkey(), 5 * LAMPORTS_PER_SOL)
            .unwrap();

        let taker_ata_a = CreateAssociatedTokenAccount::new(&mut s.svm, &s.maker, &s.mint_a)
            .owner(&taker.pubkey())
            .send()
            .unwrap();

        let taker_ata_b = CreateAssociatedTokenAccount::new(&mut s.svm, &s.maker, &s.mint_b)
            .owner(&taker.pubkey())
            .send()
            .unwrap();

        let maker_ata_b = CreateAssociatedTokenAccount::new(&mut s.svm, &s.maker, &s.mint_b)
            .owner(&s.maker.pubkey())
            .send()
            .unwrap();

        MintTo::new(&mut s.svm, &s.maker, &s.mint_b, &taker_ata_b, 500_000_000)
            .send()
            .unwrap();

        let take_ix = Instruction {
            program_id: program_id(),
            accounts: vec![
                AccountMeta::new(taker.pubkey(), true),
                AccountMeta::new(s.maker.pubkey(), false),
                AccountMeta::new_readonly(s.mint_a, false),
                AccountMeta::new_readonly(s.mint_b, false),
                AccountMeta::new(s.escrow, false),
                AccountMeta::new(s.vault, false),
                AccountMeta::new(taker_ata_a, false),
                AccountMeta::new(taker_ata_b, false),
                AccountMeta::new(maker_ata_b, false),
                AccountMeta::new_readonly(TOKEN_PROGRAM_ID, false),
            ],
            data: vec![1u8],
        };

        let msg = Message::new(&[take_ix], Some(&taker.pubkey()));
        let blockhash = s.svm.latest_blockhash();
        let tx = Transaction::new(&[&taker], msg, blockhash);
        let meta = s.svm.send_transaction(tx).expect("Take instruction failed");
        println!("Take CU: {}", meta.compute_units_consumed);

        let taker_a_balance = read_token_balance(&s.svm, &taker_ata_a);
        assert_eq!(taker_a_balance, s.amount_to_give);

        let maker_b_balance = read_token_balance(&s.svm, &maker_ata_b);
        assert_eq!(maker_b_balance, s.amount_to_receive);

        let vault_after = s.svm.get_account(&s.vault);
        assert!(
            vault_after.is_none() || vault_after.unwrap().lamports == 0,
            "vault should be closed after take"
        );

        let escrow_after = s.svm.get_account(&s.escrow);
        assert!(
            escrow_after.is_none() || escrow_after.unwrap().lamports == 0,
            "escrow should be closed after take"
        );

        println!("test_take passed");
    }

    #[test]
    fn test_cancel() {
        let mut s = setup_make(100_000_000, 500_000_000, 1_000_000_000);

        let maker_balance_before = read_token_balance(&s.svm, &s.maker_ata_a);

        let cancel_ix = Instruction {
            program_id: program_id(),
            accounts: vec![
                AccountMeta::new(s.maker.pubkey(), true),
                AccountMeta::new_readonly(s.mint_a, false),
                AccountMeta::new(s.escrow, false),
                AccountMeta::new(s.vault, false),
                AccountMeta::new(s.maker_ata_a, false),
                AccountMeta::new_readonly(TOKEN_PROGRAM_ID, false),
            ],
            data: vec![2u8],
        };

        let msg = Message::new(&[cancel_ix], Some(&s.maker.pubkey()));
        let blockhash = s.svm.latest_blockhash();
        let tx = Transaction::new(&[&s.maker], msg, blockhash);
        let meta = s
            .svm
            .send_transaction(tx)
            .expect("Cancel instruction failed");
        println!("Cancel CU: {}", meta.compute_units_consumed);

        let maker_balance_after = read_token_balance(&s.svm, &s.maker_ata_a);
        assert_eq!(maker_balance_after, maker_balance_before + s.amount_to_give);

        let vault_after = s.svm.get_account(&s.vault);
        assert!(
            vault_after.is_none() || vault_after.unwrap().lamports == 0,
            "vault should be closed after cancel"
        );

        let escrow_after = s.svm.get_account(&s.escrow);
        assert!(
            escrow_after.is_none() || escrow_after.unwrap().lamports == 0,
            "escrow should be closed after cancel"
        );

        println!("test_cancel passed");
    }

    #[test]
    fn test_cancel_fails_for_non_maker() {
        let mut s = setup_make(100_000_000, 500_000_000, 1_000_000_000);

        let attacker = Keypair::new();
        s.svm
            .airdrop(&attacker.pubkey(), 5 * LAMPORTS_PER_SOL)
            .unwrap();

        let attacker_ata_a = CreateAssociatedTokenAccount::new(&mut s.svm, &s.maker, &s.mint_a)
            .owner(&attacker.pubkey())
            .send()
            .unwrap();

        let cancel_ix = Instruction {
            program_id: program_id(),
            accounts: vec![
                AccountMeta::new(attacker.pubkey(), true),
                AccountMeta::new_readonly(s.mint_a, false),
                AccountMeta::new(s.escrow, false),
                AccountMeta::new(s.vault, false),
                AccountMeta::new(attacker_ata_a, false),
                AccountMeta::new_readonly(TOKEN_PROGRAM_ID, false),
            ],
            data: vec![2u8],
        };

        let msg = Message::new(&[cancel_ix], Some(&attacker.pubkey()));
        let blockhash = s.svm.latest_blockhash();
        let tx = Transaction::new(&[&attacker], msg, blockhash);
        let result = s.svm.send_transaction(tx);
        assert!(result.is_err(), "cancel should fail for non-maker");

        println!("test_cancel_fails_for_non_maker passed");
    }

    #[test]
    fn test_make_v2() {
        let s = setup_make_v2(100_000_000, 500_000_000, 1_000_000_000);

        let escrow_account = s.svm.get_account(&s.escrow).expect("escrow not found");
        assert_eq!(escrow_account.owner, program_id());
        assert_eq!(escrow_account.data.len(), 113);

        let vault_balance = read_token_balance(&s.svm, &s.vault);
        assert_eq!(vault_balance, s.amount_to_give);

        let maker_balance = read_token_balance(&s.svm, &s.maker_ata_a);
        assert_eq!(maker_balance, 1_000_000_000 - s.amount_to_give);

        println!("test_make_v2 passed");
    }

    #[test]
    fn test_take_v2() {
        let mut s = setup_make_v2(100_000_000, 500_000_000, 1_000_000_000);

        let taker = Keypair::new();
        s.svm
            .airdrop(&taker.pubkey(), 5 * LAMPORTS_PER_SOL)
            .unwrap();

        let taker_ata_a = CreateAssociatedTokenAccount::new(&mut s.svm, &s.maker, &s.mint_a)
            .owner(&taker.pubkey())
            .send()
            .unwrap();

        let taker_ata_b = CreateAssociatedTokenAccount::new(&mut s.svm, &s.maker, &s.mint_b)
            .owner(&taker.pubkey())
            .send()
            .unwrap();

        let maker_ata_b = CreateAssociatedTokenAccount::new(&mut s.svm, &s.maker, &s.mint_b)
            .owner(&s.maker.pubkey())
            .send()
            .unwrap();

        MintTo::new(&mut s.svm, &s.maker, &s.mint_b, &taker_ata_b, 500_000_000)
            .send()
            .unwrap();

        let take_ix = Instruction {
            program_id: program_id(),
            accounts: vec![
                AccountMeta::new(taker.pubkey(), true),
                AccountMeta::new(s.maker.pubkey(), false),
                AccountMeta::new_readonly(s.mint_a, false),
                AccountMeta::new_readonly(s.mint_b, false),
                AccountMeta::new(s.escrow, false),
                AccountMeta::new(s.vault, false),
                AccountMeta::new(taker_ata_a, false),
                AccountMeta::new(taker_ata_b, false),
                AccountMeta::new(maker_ata_b, false),
                AccountMeta::new_readonly(TOKEN_PROGRAM_ID, false),
            ],
            data: vec![4u8],
        };

        let msg = Message::new(&[take_ix], Some(&taker.pubkey()));
        let blockhash = s.svm.latest_blockhash();
        let tx = Transaction::new(&[&taker], msg, blockhash);
        let meta = s
            .svm
            .send_transaction(tx)
            .expect("TakeV2 instruction failed");
        println!("TakeV2 CU: {}", meta.compute_units_consumed);

        let taker_a_balance = read_token_balance(&s.svm, &taker_ata_a);
        assert_eq!(taker_a_balance, s.amount_to_give);

        let maker_b_balance = read_token_balance(&s.svm, &maker_ata_b);
        assert_eq!(maker_b_balance, s.amount_to_receive);

        let escrow_after = s.svm.get_account(&s.escrow);
        assert!(
            escrow_after.is_none() || escrow_after.unwrap().lamports == 0,
            "escrow should be closed after take_v2"
        );

        println!("test_take_v2 passed");
    }

    #[test]
    fn test_cancel_v2() {
        let mut s = setup_make_v2(100_000_000, 500_000_000, 1_000_000_000);

        let maker_balance_before = read_token_balance(&s.svm, &s.maker_ata_a);

        let cancel_ix = Instruction {
            program_id: program_id(),
            accounts: vec![
                AccountMeta::new(s.maker.pubkey(), true),
                AccountMeta::new_readonly(s.mint_a, false),
                AccountMeta::new(s.escrow, false),
                AccountMeta::new(s.vault, false),
                AccountMeta::new(s.maker_ata_a, false),
                AccountMeta::new_readonly(TOKEN_PROGRAM_ID, false),
            ],
            data: vec![5u8],
        };

        let msg = Message::new(&[cancel_ix], Some(&s.maker.pubkey()));
        let blockhash = s.svm.latest_blockhash();
        let tx = Transaction::new(&[&s.maker], msg, blockhash);
        let meta = s
            .svm
            .send_transaction(tx)
            .expect("CancelV2 instruction failed");
        println!("CancelV2 CU: {}", meta.compute_units_consumed);

        let maker_balance_after = read_token_balance(&s.svm, &s.maker_ata_a);
        assert_eq!(maker_balance_after, maker_balance_before + s.amount_to_give);

        let escrow_after = s.svm.get_account(&s.escrow);
        assert!(
            escrow_after.is_none() || escrow_after.unwrap().lamports == 0,
            "escrow should be closed after cancel_v2"
        );

        println!("test_cancel_v2 passed");
    }
}
