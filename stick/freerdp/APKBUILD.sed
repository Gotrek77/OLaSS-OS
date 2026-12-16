s/^pkgrel=.*/pkgrel=100/
/^pkgrel=/a\options="!check"
s/^options="\(.*\)"/options="\1 !check"/
s/-DWITH_FFMPEG=OFF/-DWITH_FFMPEG=ON -DWITH_FFMPEG_HWACCEL=ON -DCHANNEL_RDPECAM_CLIENT=ON/
s/-DWITH_VIDEO_FFMPEG=OFF/-DWITH_VIDEO_FFMPEG=ON/
s/-DWITH_SWSCALE=OFF/-DWITH_SWSCALE=ON/
/^makedepends="/a\	ffmpeg-dev v4l-utils-dev linux-headers
