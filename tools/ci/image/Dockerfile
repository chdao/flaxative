# The CI image of ci.yaml's Linux job and release.yaml's AppImage job (#1532): ubuntu:22.04 (the glibc 2.35 baseline) with the
# system packages of tools/ci/linux-packages.sh already installed, so the job skips the ~4.5
# minutes it otherwise spends installing them on every run.
#
# Build and publish it from a checkout of the commit whose script it should carry (the tag is
# the script's hash, so a new image is needed only when the script changes):
#
#   tag=$(sha256sum tools/ci/linux-packages.sh | cut -c1-12)
#   docker build -f tools/ci/image/Dockerfile -t git.forked.io/charles/fluxer-native-ci:$tag tools/ci
#   docker login git.forked.io          # user charles, a token with the write:package scope
#   docker push git.forked.io/charles/fluxer-native-ci:$tag
#
# then set the repository's Actions variable (Settings, Actions, Variables)
#   FLUXER_CI_IMAGE = git.forked.io/charles/fluxer-native-ci:<tag>
# The fluxer-linux runner's docker must be able to pull it (a public package, or a docker login
# on the runner VM). Unset the variable to go back to the bare ubuntu:22.04.
#
# An image whose script differs from the checked-out one is not trusted: the job compares
# /etc/fluxer-ci-image with the script's hash and runs the script again (a top-up) on a mismatch,
# so a stale image costs time, never correctness. The versions below must match ci.yaml's env.
FROM ubuntu:22.04

ENV CLANG_VERSION=21 \
    CUDA_VERSION=12-9 \
    CUDA_HOME=/usr/local/cuda-12.9 \
    CXX=clang++-21 \
    VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json

COPY linux-packages.sh /opt/fluxer-ci/linux-packages.sh
RUN bash /opt/fluxer-ci/linux-packages.sh \
    && apt-get clean \
    && rm -rf /var/lib/apt/lists/* /tmp/cuda-keyring.deb
