package local.mike.autowirelessadb;

import android.app.job.JobParameters;
import android.app.job.JobService;
import android.util.Log;

public class EnableAdbJobService extends JobService {
    @Override
    public boolean onStartJob(JobParameters params) {
        final int jobId = params.getJobId();
        Log.i(AdbAutoEnabler.TAG, "EnableAdbJobService.onStartJob jobId=" + jobId);
        new Thread(() -> {
            try {
                AdbAutoEnabler.tryEnableWithRetry(getApplicationContext());
                if (AdbAutoEnabler.isUserUnlocked(getApplicationContext())) {
                    AgentDaemonService.ensureStarted(getApplicationContext());
                }
            } finally {
                jobFinished(params, false);
            }
        }, "enable-adb-job-" + jobId).start();
        return true;
    }

    @Override
    public boolean onStopJob(JobParameters params) {
        return false;
    }
}
