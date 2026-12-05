#!/usr/bin/env bash
# Central image profile definitions.
#
# Features describe capabilities inside a rootfs. Profiles compose those
# capabilities into a product variant. Targets only package the selected
# profile into an artifact such as a tarball, container, ISO, or disk image.

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
    echo "error: scripts/lib/image-profiles.sh must be sourced, not executed" >&2
    exit 1
fi

# Shared non-desktop runtime used by WSL and Docker.
IMAGE_FEATURES_HEADLESS_RUNTIME="base,yuos-core,browser,systemd,gpu-drivers,apt-source,qwen3-embedding"

# Local virtual-machine profiles. local-user enables first-run setup without
# preseeded credentials. Cloud platforms create accounts through cloud-init.
IMAGE_FEATURES_VM="base,yuos-core,systemd,kernel,grub-disk,vm,gpu-drivers,apt-source,local-user"
IMAGE_FEATURES_DESKTOP_VM="base,yuos-core,systemd,kernel,desktop,melotts,qwen3-asr,qwen3-embedding,vmware,copilot-cli,grub-disk,vm,apt-source,local-user"

# Generalized Azure profiles. They must never include local-user.
IMAGE_FEATURES_AZURE="base,yuos-core,systemd,kernel,grub-disk,vm,gpu-drivers,apt-source,cloud-init,azure"
IMAGE_FEATURES_AZURE_DESKTOP="base,yuos-core,systemd,kernel,desktop,melotts,qwen3-asr,qwen3-embedding,copilot-cli,grub-disk,vm,apt-source,cloud-init,azure"

# Bootable media profiles.
IMAGE_FEATURES_LIVE="base,yuos-core,systemd,kernel,wifi-board-data,desktop,melotts,qwen3-asr,qwen3-embedding,live,gpu-drivers,apt-source"
IMAGE_FEATURES_INSTALLER="base,yuos-core,systemd,kernel,wifi-board-data,grub-disk,desktop,melotts,qwen3-asr,qwen3-embedding,live,installer,gpu-drivers,apt-source"
IMAGE_FEATURES_DESKTOP_INSTALLER="base,yuos-core,systemd,kernel,wifi-board-data,grub-disk,desktop,melotts,qwen3-asr,qwen3-embedding,live,installer,gpu-drivers,apt-source"
IMAGE_FEATURES_ASAHI="base,yuos-core,systemd,kernel,desktop,melotts,qwen3-asr,qwen3-embedding,grub-disk,apt-source,kernel-platform,local-user"

case ",$IMAGE_FEATURES_VM," in
    *,local-user,*) ;;
    *)
        echo "error: the default headless VM profile must include local-user" >&2
        return 1
        ;;
esac

case ",$IMAGE_FEATURES_VM," in
    *,cloud-init,*)
        echo "error: the local VM profile must not include cloud-init" >&2
        return 1
        ;;
esac

case ",$IMAGE_FEATURES_AZURE,$IMAGE_FEATURES_AZURE_DESKTOP," in
    *,local-user,*)
        echo "error: generalized cloud profiles must not include local-user" >&2
        return 1
        ;;
esac
