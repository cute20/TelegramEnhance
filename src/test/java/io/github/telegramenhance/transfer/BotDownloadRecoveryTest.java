package io.github.telegramenhance.transfer;

import static org.junit.jupiter.api.Assertions.*;
import static org.mockito.Mockito.*;
import io.github.telegramenhance.config.AppPaths;
import io.github.telegramenhance.library.ResourceModels.*;
import io.github.telegramenhance.security.SecretProtector;
import io.github.telegramenhance.storage.Database;
import io.github.telegramenhance.telegram.*;
import io.github.telegramenhance.transfer.DownloadModels.*;
import java.nio.file.Path;
import java.util.*;
import java.util.concurrent.*;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

class BotDownloadRecoveryTest {
    @Test void aPersistedBareStartFailsWithAnActionableErrorInsteadOfCollectingTheHomeMenuForever(){
        try(var f=new Fixture()){
            f.database.write(c->{try(var q=c.prepareStatement("UPDATE bot_download_recovery SET request_cipher='encrypted:/start' WHERE task_id=?")){q.setString(1,f.task.id());q.executeUpdate();}return null;});
            assertThrows(BotRecoveryStore.ResourceRequestRequired.class,()->f.recovery().recover(f.task,1,()->{}));
            verifyNoInteractions(f.reader,f.previews);
        }
    }
    @Test void aConfirmedRequestWithNoResourceReplyCanBeRetriedOnTheNextScheduledTurn(){
        try(var f=new Fixture()){
            when(f.previews.openRecovery(anyString(),anyString())).thenReturn(CompletableFuture.failedFuture(new IllegalArgumentException("尚未找到当前资源的可靠回复边界")));
            assertThrows(DownloadFileReader.TemporarilyUnavailable.class,()->f.shortRecovery().recover(f.task,1,()->{}));
            assertEquals("IDLE",f.store.state(f.task).phase());
            assertThrows(DownloadFileReader.TemporarilyUnavailable.class,()->f.shortRecovery().recover(f.task,1,()->{}));
            verify(f.reader,times(2)).sendResourceRequest(any(),anyString(),eq(1L),any());
            verify(f.previews,never()).press(anyString(),any(),any());
        }
    }
    @TempDir Path directory;
    @Test void reacquiresTheSameFileUnderANewMessageWithoutCreatingADownloadTask(){
        try(var f=new Fixture()){
            assertTrue(f.recovery().recover(f.task,1,()->{}));
            verify(f.reader,times(1)).sendResourceRequest(any(),eq("/start secret"),eq(1L),any());
            assertEquals("201",f.store.source(f.task,f.task.items().getFirst()).file().media().message().messageId());
            assertEquals(1,f.repository.list("1",20,0).size());assertEquals("101",f.repository.task("1",f.task.id()).items().getFirst().file().media().message().messageId());
        }
    }
    @Test void anUncertainRequestIsReconciledAfterRestartWithoutRepeatingTheSend(){
        try(var f=new Fixture()){
            doThrow(new IllegalArgumentException("unknown")).when(f.reader).sendResourceRequest(any(),anyString(),anyLong(),any());
            assertThrows(DownloadFileReader.TemporarilyUnavailable.class,()->f.recovery().recover(f.task,1,()->{}));
            assertEquals("REQUESTED",f.store.state(f.task).phase());
            assertTrue(f.recovery().recover(f.task,1,()->{}));
            verify(f.reader,times(1)).sendResourceRequest(any(),anyString(),anyLong(),any());
        }
    }
    @Test void aProvenSendPreflightFailureCanRetryInsteadOfWaitingForAnImpossibleReceipt(){
        try(var f=new Fixture()){
            doThrow(new BotReader.OperationNotInvoked(new IllegalArgumentException("read timeout"))).when(f.reader).sendResourceRequest(any(),anyString(),anyLong(),any());
            assertThrows(DownloadFileReader.TemporarilyUnavailable.class,()->f.recovery().recover(f.task,1,()->{}));assertEquals("IDLE",f.store.state(f.task).phase());
            doReturn(null).when(f.reader).sendResourceRequest(any(),anyString(),anyLong(),any());assertTrue(f.recovery().recover(f.task,1,()->{}));
        }
    }
    @Test void aProvenCallbackPreflightFailureCanRetryTheSamePageWithOneEventualMutation(){
        try(var f=new Fixture()){
            f.store.claim(f.task,"150");f.store.confirm(f.task,"151");var view=f.view("MORE","button");
            when(f.previews.openRecovery(anyString(),anyString())).thenReturn(CompletableFuture.completedFuture(view));when(f.previews.refresh(anyString())).thenReturn(CompletableFuture.completedFuture(view));
            when(f.previews.recoverySnapshot(anyString(),anyLong())).thenReturn(CompletableFuture.completedFuture(new BotDownloadService.RecoverySnapshot(null,List.of(),"151","same-page")));
            var invocations=new java.util.concurrent.atomic.AtomicInteger();var mutations=new java.util.concurrent.atomic.AtomicInteger();
            when(f.previews.press(anyString(),any(),any())).thenAnswer(call->{if(invocations.getAndIncrement()==0)return CompletableFuture.failedFuture(new BotReader.OperationNotInvoked(new IllegalArgumentException("read timeout")));mutations.incrementAndGet();return CompletableFuture.failedFuture(new IllegalArgumentException("native outcome unknown"));});
            assertThrows(DownloadFileReader.TemporarilyUnavailable.class,()->f.shortRecovery().recover(f.task,1,()->{}));assertNull(f.store.state(f.task).pendingSignature());
            assertThrows(DownloadFileReader.TemporarilyUnavailable.class,()->f.shortRecovery().recover(f.task,1,()->{}));assertEquals(1,mutations.get());assertNotNull(f.store.state(f.task).pendingSignature());
        }
    }
    @Test void anUnknownCallbackIsNeverReclickedOnTheNextRecoveryTurn(){
        try(var f=new Fixture()){
            f.store.claim(f.task,"150");f.store.confirm(f.task,"151");
            var view=f.view("MORE","button");
            when(f.previews.openRecovery(anyString(),anyString())).thenReturn(CompletableFuture.completedFuture(view));when(f.previews.refresh(anyString())).thenReturn(CompletableFuture.completedFuture(view));
            when(f.previews.recoverySnapshot(anyString(),anyLong())).thenReturn(CompletableFuture.completedFuture(new BotDownloadService.RecoverySnapshot(null,List.of(),"151","unchanged-page")));
            when(f.previews.press(anyString(),any(),any())).thenReturn(CompletableFuture.failedFuture(new IllegalArgumentException("unknown")));
            for(int i=0;i<2;i++)assertThrows(DownloadFileReader.TemporarilyUnavailable.class,()->f.shortRecovery().recover(f.task,1,()->{}));
            verify(f.previews,times(1)).press(anyString(),any(),any());assertNotNull(f.store.state(f.task).pendingSignature());
            verify(f.reader,never()).sendResourceRequest(any(),anyString(),anyLong(),any());
        }
    }
    @Test void aDifferentRequestCannotReplaceTheOriginalSources(){
        try(var f=new Fixture()){
            when(f.previews.recoverySnapshot(anyString(),anyLong())).thenReturn(CompletableFuture.completedFuture(new BotDownloadService.RecoverySnapshot(f.post(f.fresh),List.of(f.fresh),"999","other-resource")));
            assertThrows(DownloadFileReader.TemporarilyUnavailable.class,()->f.recovery().recover(f.task,1,()->{}));
            assertNull(f.store.source(f.task,f.task.items().getFirst()));
        }
    }
    @Test void stoppingBeforeRecoveryPreventsBothRequestAndPagination(){
        try(var f=new Fixture()){
            assertThrows(DownloadFileStore.Stopped.class,()->f.recovery().recover(f.task,1,()->{throw new DownloadFileStore.Stopped();}));
            verifyNoInteractions(f.reader,f.previews);assertEquals("IDLE",f.store.state(f.task).phase());
        }
    }
    @Test void unrelatedPageEditsAfterRestartCannotAuthorizeRepeatingAnUnknownCallback(){
        try(var f=new Fixture()){
            f.store.claim(f.task,"150");f.store.confirm(f.task,"151");var view=f.view("MORE","button");
            when(f.previews.openRecovery(anyString(),anyString())).thenReturn(CompletableFuture.completedFuture(view));when(f.previews.refresh(anyString())).thenReturn(CompletableFuture.completedFuture(view));
            when(f.previews.recoverySnapshot(anyString(),anyLong())).thenReturn(CompletableFuture.completedFuture(new BotDownloadService.RecoverySnapshot(null,List.of(),"151","old-page-with-ad")));
            when(f.previews.press(anyString(),any(),any())).thenReturn(CompletableFuture.failedFuture(new IllegalArgumentException("unknown")));
            assertThrows(DownloadFileReader.TemporarilyUnavailable.class,()->f.shortRecovery().recover(f.task,1,()->{}));
            when(f.previews.recoverySnapshot(anyString(),anyLong())).thenReturn(CompletableFuture.completedFuture(new BotDownloadService.RecoverySnapshot(null,List.of(),"151","new-ad-same-page")));
            assertThrows(DownloadFileReader.TemporarilyUnavailable.class,()->f.shortRecovery().recover(f.task,1,()->{}));
            verify(f.previews,times(1)).press(anyString(),any(),any());
        }
    }
    @Test void aRateLimitedReadCannotForgetAnUnknownCallback(){
        try(var f=new Fixture()){
            f.store.claim(f.task,"150");f.store.confirm(f.task,"151");f.store.pending(f.task,"unknown-callback");
            when(f.previews.openRecovery(anyString(),anyString())).thenReturn(CompletableFuture.failedFuture(new BotReader.RetryableRefusal("wait",3_600_000)));
            var wait=assertThrows(DownloadFileReader.TemporarilyUnavailable.class,()->f.recovery().recover(f.task,1,()->{}));
            assertEquals(3_600_000,wait.minimumDelayMillis());assertEquals("unknown-callback",f.store.state(f.task).pendingSignature());
        }
    }
    @Test void metadataTimeoutsRemainRetryableAndRetainTheUncertainReplay(){
        try(var f=new Fixture()){
            when(f.reader.latestMessageId(any(),anyLong())).thenThrow(new IllegalArgumentException("timeout"));
            assertThrows(DownloadFileReader.TemporarilyUnavailable.class,()->f.recovery().recover(f.task,1,()->{}));assertEquals("IDLE",f.store.state(f.task).phase());
            f.store.claim(f.task,"150");when(f.reader.confirmResourceRequest(any(),anyString(),anyString(),anyLong())).thenThrow(new IllegalArgumentException("timeout"));
            assertThrows(DownloadFileReader.TemporarilyUnavailable.class,()->f.recovery().recover(f.task,1,()->{}));assertEquals("REQUESTED",f.store.state(f.task).phase());
        }
    }
    @Test void aRateLimitedPersistedPreviewDoesNotFallThroughToOpeningAnotherPreview(){
        try(var f=new Fixture()){
            f.store.claim(f.task,"150");f.store.confirm(f.task,"151");f.store.preview(f.task,"persisted");f.store.pending(f.task,"unknown-callback");
            when(f.previews.refresh("persisted")).thenReturn(CompletableFuture.failedFuture(new BotReader.RetryableRefusal("wait",3_600_000)));
            var wait=assertThrows(DownloadFileReader.TemporarilyUnavailable.class,()->f.recovery().recover(f.task,1,()->{}));assertEquals(3_600_000,wait.minimumDelayMillis());
            verify(f.previews,never()).openRecovery(anyString(),anyString());assertEquals("unknown-callback",f.store.state(f.task).pendingSignature());
        }
    }
    @Test void aReusedPreviewMustRevalidateTheDeepOutgoingRequestBoundary(){
        try(var f=new Fixture()){
            f.store.claim(f.task,"150");f.store.confirm(f.task,"151");f.store.preview(f.task,"persisted");
            doThrow(new IllegalArgumentException("newer outgoing request")).when(f.reader).validateRecoveryBoundary(any(),eq("151"),eq(1L));
            assertThrows(DownloadFileReader.TemporarilyUnavailable.class,()->f.recovery().recover(f.task,1,()->{}));
            verify(f.previews,never()).refresh(anyString());verify(f.previews,never()).press(anyString(),any(),any());
        }
    }
    @Test void aConfirmedFullwidthWindowAdvanceCanContinueToTheNextPageWithoutRepeatingTheWindow(){
        try(var f=new Fixture()){
            f.store.claim(f.task,"150");f.store.confirm(f.task,"151");
            var first=f.window("１０","window","WINDOW");var next=f.window("１１","page11","PAGE");
            when(f.previews.openRecovery(anyString(),anyString())).thenReturn(CompletableFuture.completedFuture(first));when(f.previews.refresh(anyString())).thenReturn(CompletableFuture.completedFuture(first));
            when(f.previews.recoverySnapshot(anyString(),anyLong())).thenReturn(CompletableFuture.completedFuture(new BotDownloadService.RecoverySnapshot(null,List.of(),"151","same-resource")));
            when(f.previews.press(anyString(),any(),any())).thenReturn(CompletableFuture.failedFuture(new IllegalArgumentException("unknown")));
            assertThrows(DownloadFileReader.TemporarilyUnavailable.class,()->f.shortRecovery().recover(f.task,1,()->{}));
            when(f.previews.openRecovery(anyString(),anyString())).thenReturn(CompletableFuture.completedFuture(next));when(f.previews.refresh(anyString())).thenReturn(CompletableFuture.completedFuture(next));
            assertThrows(DownloadFileReader.TemporarilyUnavailable.class,()->f.shortRecovery().recover(f.task,1,()->{}));
            var inputs=org.mockito.ArgumentCaptor.forClass(BotDownloadService.Press.class);verify(f.previews,times(2)).press(anyString(),inputs.capture(),any());
            assertEquals(List.of("window","page11"),inputs.getAllValues().stream().map(BotDownloadService.Press::buttonId).toList());
        }
    }
    private final class Fixture implements AutoCloseable{
        final Database database=new Database(new AppPaths(directory.resolve(UUID.randomUUID().toString())));final DownloadRepository repository=new DownloadRepository(database);
        final BotRecoveryStore store=new BotRecoveryStore(database,new SecretProtector(){public String protect(String s){return "encrypted:"+s;}public String unprotect(String s){return s.substring(10);}});
        final BotReader reader=mock(BotReader.class);final BotDownloadService previews=mock(BotDownloadService.class);
        final FrozenFile original=file("101"),fresh=file("201");final Task task;
        Fixture(){
            task=repository.createBot("1",UUID.randomUUID().toString(),"f",post(original),directory.resolve("out"),List.of(original),store,"/start secret");
            when(reader.latestMessageId(any(),anyLong())).thenReturn("150");when(reader.confirmResourceRequest(any(),anyString(),anyString(),anyLong())).thenReturn("151");
            when(previews.openRecovery(anyString(),anyString())).thenReturn(CompletableFuture.completedFuture(view("END",null)));when(previews.refresh(anyString())).thenReturn(CompletableFuture.completedFuture(view("END",null)));
            when(previews.recoverySnapshot(anyString(),anyLong())).thenReturn(CompletableFuture.completedFuture(new BotDownloadService.RecoverySnapshot(post(fresh),List.of(fresh),"151","fresh-page")));
        }
        BotDownloadRecovery recovery(){return new BotDownloadRecovery(store,reader,previews,System::nanoTime,TimeUnit.SECONDS.toNanos(2));}
        BotDownloadRecovery shortRecovery(){return new BotDownloadRecovery(store,reader,previews,System::nanoTime,TimeUnit.MILLISECONDS.toNanos(20));}
        FrozenFile file(String id){var ref=new MessageRef("71",id,null);var media=new Media("1:71:"+id+":0",ref,"BOT","DOCUMENT","same.bin",11,"");return new FrozenFile(media,"stable",11,"same.bin",new BotFileReference(7,"private-reference"));}
        Post post(FrozenFile file){return new Post("bot:72:71:100","1","71","bot","100","title","",null,List.of(file.media().message()),List.of(file.media()),null,null,List.of(),false,"PARTIAL",List.of());}
        BotDownloadService.View view(String page,String button){return new BotDownloadService.View("preview",1,new BotReader.Target("71","72","bot"),List.of(),List.of(),"100",button,page,1,1,"READY",null,null,true,null,true,0);}
        BotDownloadService.View window(String label,String action,String kind){
            var buttons=List.of(new BotDownloadService.Button("number",label,"PAGE","100",0,0,true),new BotDownloadService.Button(action,"next",kind,"100",1,0,true));
            return new BotDownloadService.View("preview",1,new BotReader.Target("71","72","bot"),List.of(new BotDownloadService.Message("100","page 10/30",List.of(),buttons)),List.of(),"100",action,"MORE",10,30,"READY",null,null,true,null,true,0);
        }
        public void close(){database.close();}
    }
}
