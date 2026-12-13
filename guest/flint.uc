'use strict';
import { popen } from 'fs';

function check(cmd) {
    let proc = popen(cmd);
    if (!proc) return false;
    let result = trim(proc.read('all'));
    proc.close();
    return result == 'ok';
}

return {
    'flint.lab': {
        check: {
            call: function() {
                return {
                    firewall: check('/sbin/fw4 check >/dev/null 2>&1 && echo ok'),
                    wireguard: check('/usr/libexec/flint-pair 2>/dev/null && echo ok')
                };
            }
        }
    }
};
