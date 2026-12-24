#!/usr/bin/env sh
#
# name: Switch to Hybrid Graphics
# icon: preferences-system-symbolic
# description: Use integrated GPU for display; applications may request discrete
# keywords: integrated graphics switch intel nvidia hybrid 显卡 切换显卡

gnome-terminal -- sh -c '
    if system76-power graphics hybrid; then
        echo "Successfully switched. You may now reboot"
    else
        echo "Failed to switch\nPress key to exit"
    fi
    
    read x  
'
