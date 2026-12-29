# WSL 2 only. Keep the user's target selection, including across worktrees.
case "$CARGO_TARGET_DIR" in
    /mnt/[a-zA-Z]/*)
        echo "BLKit: Cargo is using a Windows drive. For faster builds, keep the checkout and target in the WSL filesystem." >&2
        ;;
esac
