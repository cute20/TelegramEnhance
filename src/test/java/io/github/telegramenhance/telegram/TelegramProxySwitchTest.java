package io.github.telegramenhance.telegram;

import static org.junit.jupiter.api.Assertions.*;
import static org.mockito.Mockito.*;
import io.github.telegramenhance.api.WorkbenchController;
import io.github.telegramenhance.config.AppPaths;
import io.github.telegramenhance.security.SecretProtector;
import io.github.telegramenhance.storage.Database;
import io.github.telegramenhance.storage.SettingsService;
import io.github.telegramenhance.storage.SettingsService.*;
import it.tdlight.TelegramClient;
import it.tdlight.jni.TdApi;
import java.lang.reflect.Field;
import java.nio.file.Path;
import java.util.*;
import java.util.concurrent.*;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

class TelegramProxySwitchTest {
    private static final String HASH="0123456789abcdef0123456789abcdef";
    @TempDir Path directory;

    @Test void savingOnlyTheProxyWhileAuthorizedUsesTheExistingClientAndKeepsTheAccountAndGeneration()throws Exception{
        try(var f=new Fixture()){
            Object response=assertDoesNotThrow(()->f.controller.save(f.update("")));
            response=result(response);
            assertEquals("HTTP",assertInstanceOf(SettingsView.class,response).proxy().type());
            assertEquals("HTTP",f.settings.view().proxy().type());
            assertEquals(1,f.service.sessionGeneration());assertEquals("1",f.service.accountId());
            assertEquals("READY",f.service.status().authState());
            verify(f.client,never()).sendAsync(any(TdApi.Close.class));
            verify(f.client,never()).sendAsync(any(TdApi.LogOut.class));
            verify(f.client).sendAsync(any(TdApi.AddProxy.class));
        }
    }

    @Test void resubmittingTheSameApiHashDoesNotTurnAProxySaveIntoACredentialChange()throws Exception{
        try(var f=new Fixture()){
            Object response=assertDoesNotThrow(()->f.controller.save(f.update(HASH)));
            response=result(response);
            assertEquals("HTTP",assertInstanceOf(SettingsView.class,response).proxy().type());
            assertEquals(HASH,f.settings.credentials().apiHash());
        }
    }

    @Test void activeApiCredentialChangesAreRejectedBeforeNativeOrStoredSettingsChange()throws Exception{
        for(var update:List.of(new SettingsUpdate(1002,"",proxyInput()),new SettingsUpdate(1001,"abcdef0123456789abcdef0123456789",proxyInput())))try(var f=new Fixture()){
            var before=f.settings.credentials();
            var error=assertThrows(IllegalArgumentException.class,()->f.save(update));
            assertTrue(error.getMessage().contains("API"));assertEquals(before,f.settings.credentials());verifyNoInteractions(f.client);
        }
    }

    @Test void aFailedCandidateHandshakeLeavesTheOldProxyAndStoredSecretsUntouched()throws Exception{
        try(var f=new Fixture()){
            var before=f.settings.credentials();
            when(f.client.sendAsync(any(TdApi.TestProxy.class))).thenReturn(CompletableFuture.failedFuture(new IllegalStateException("private new-password")));
            var error=assertThrows(IllegalArgumentException.class,()->f.save(f.update("")));
            assertTrue(error.getMessage().contains("检查"));assertFalse(error.getMessage().contains("new-password"));
            assertEquals(before,f.settings.credentials());verify(f.client,never()).sendAsync(any(TdApi.AddProxy.class));
            assertEquals("1",f.service.accountId());assertEquals(1,f.service.sessionGeneration());
        }
    }

    @Test void aNativeApplyFailureRestoresTheOriginalResolvedProxyBeforeReportingFailure()throws Exception{
        try(var f=new Fixture()){
            var before=f.settings.credentials();
            when(f.client.sendAsync(any(TdApi.AddProxy.class))).thenReturn(CompletableFuture.failedFuture(new IllegalStateException("private")),CompletableFuture.completedFuture(new TdApi.AddedProxy()));
            var error=assertThrows(IllegalArgumentException.class,()->f.save(f.update("")));
            assertTrue(error.getMessage().contains("恢复"));assertFalse(error.getMessage().contains("private"));
            var captor=org.mockito.ArgumentCaptor.forClass(TdApi.AddProxy.class);verify(f.client,times(2)).sendAsync(captor.capture());
            assertEquals(1080,captor.getAllValues().getLast().proxy.port);
            assertInstanceOf(TdApi.ProxyTypeSocks5.class,captor.getAllValues().getLast().proxy.type);
            assertEquals(before,f.settings.credentials());
        }
    }

    @Test void anUnconfirmedRollbackIsNotPresentedAsARestoredConnection()throws Exception{
        try(var f=new Fixture()){
            when(f.client.sendAsync(any(TdApi.AddProxy.class))).thenReturn(CompletableFuture.failedFuture(new IllegalStateException("private password")));
            var error=assertThrows(IllegalStateException.class,()->f.save(f.update("")));
            assertTrue(error.getMessage().contains("回退未确认"));assertFalse(error.getMessage().contains("password"));
            assertEquals("SOCKS5",f.settings.view().proxy().type());
        }
    }

    @Test void savingTheOldConfigurationAfterAnUnconfirmedRollbackStillReappliesItNatively()throws Exception{
        try(var f=new Fixture()){
            when(f.client.sendAsync(any(TdApi.AddProxy.class))).thenReturn(CompletableFuture.failedFuture(new IllegalStateException("private")));
            assertThrows(IllegalStateException.class,()->f.save(f.update("")));
            clearInvocations(f.client);
            when(f.client.sendAsync(any(TdApi.AddProxy.class))).thenReturn(CompletableFuture.completedFuture(new TdApi.AddedProxy()));
            f.save(new SettingsUpdate(1001,"",new ProxyInput("SOCKS5","127.0.0.1",1080,"old-user","")));
            verify(f.client).sendAsync(any(TdApi.AddProxy.class));
            assertNull(f.service.status().error());assertEquals("READY",f.service.status().authState());
        }
    }

    @Test void directModeDisablesTheProxyWithoutClosingTheAuthorizedClient()throws Exception{
        try(var f=new Fixture()){
            var saved=f.save(new SettingsUpdate(1001,"",new ProxyInput("DIRECT","",0,"","")));
            assertEquals("DIRECT",saved.proxy().type());verify(f.client).sendAsync(any(TdApi.DisableProxy.class));
            verify(f.client,never()).sendAsync(any(TdApi.TestProxy.class));verify(f.client,never()).sendAsync(any(TdApi.Close.class));
            assertEquals("READY",f.service.status().authState());
        }
    }

    @Test void savingSystemModeAgainRereadsTheCurrentSystemAddress()throws Exception{
        try(var f=new Fixture()){
            f.systemValues.put("ProxyEnable",1);f.systemValues.put("ProxyServer","127.0.0.1:9001");
            var input=new SettingsUpdate(1001,"",new ProxyInput("SYSTEM","",0,"",""));
            assertEquals("SYSTEM",f.save(input).proxy().type());
            f.systemValues.put("ProxyServer","127.0.0.1:9002");f.save(input);
            var captor=org.mockito.ArgumentCaptor.forClass(TdApi.AddProxy.class);verify(f.client,times(2)).sendAsync(captor.capture());
            assertEquals(List.of(9001,9002),captor.getAllValues().stream().map(p->p.proxy.port).toList());
            assertEquals("SYSTEM",f.settings.credentials().proxy().type());
        }
    }

    @Test void offlineSavesAndNoOpActiveSavesDoNotChangeTheNativeNetwork()throws Exception{
        try(var f=new Fixture()){
            f.save(new SettingsUpdate(1001,"",new ProxyInput("SOCKS5","127.0.0.1",1080,"old-user","")));
            verifyNoInteractions(f.client);
            set(f.service,"connecting",false);set(f.service,"authState","CLOSED");
            assertEquals(1002,f.save(new SettingsUpdate(1002,"",proxyInput())).apiId());verifyNoInteractions(f.client);
        }
    }

    @Test void aProxySwitchDoesNotInvalidateAnAlreadyRunningDownloadFuture()throws Exception{
        try(var f=new Fixture()){
            var pending=new CompletableFuture<TdApi.File>();when(f.client.sendAsync(any(TdApi.DownloadFile.class))).thenReturn(pending);
            var download=f.service.downloadInSession(1,new TdApi.DownloadFile(7,1,0,0,true));f.save(f.update(""));
            assertFalse(download.isDone());assertFalse(pending.isCancelled());
            var file=new TdApi.File();pending.complete(file);assertSame(file,download.join());assertEquals(1,f.service.sessionGeneration());
        }
    }

    @Test void aShutdownDuringCandidateTestingCannotApplyOrPersistTheCandidate()throws Exception{
        try(var f=new Fixture()){
            when(f.client.sendAsync(any(TdApi.TestProxy.class))).thenAnswer(call->{set(f.service,"stopping",true);return CompletableFuture.completedFuture(new TdApi.Ok());});
            assertThrows(IllegalStateException.class,()->f.save(f.update("")));
            assertEquals("SOCKS5",f.settings.view().proxy().type());verify(f.client,never()).sendAsync(any(TdApi.AddProxy.class));
        }
    }

    @Test void aPersistenceFailureRestoresTheNativeProxyAndDoesNotOverwriteAnotherSavedConfiguration()throws Exception{
        try(var f=new Fixture()){
            var external=new SettingsUpdate(1001,"",new ProxyInput("HTTP","external.example",8082,"",""));
            var calls=new java.util.concurrent.atomic.AtomicInteger();
            when(f.client.sendAsync(any(TdApi.AddProxy.class))).thenAnswer(call->{
                if(calls.getAndIncrement()==0)f.settings.save(external);
                return CompletableFuture.completedFuture(new TdApi.AddedProxy());
            });
            assertThrows(IllegalArgumentException.class,()->f.save(f.update("")));
            assertEquals("external.example",f.settings.view().proxy().host());assertEquals(8082,f.settings.view().proxy().port());
            var captor=org.mockito.ArgumentCaptor.forClass(TdApi.AddProxy.class);verify(f.client,times(2)).sendAsync(captor.capture());
            assertEquals(1080,captor.getAllValues().getLast().proxy.port);
        }
    }

    @Test void malformedProxyInputCannotMutateTheActiveClientOrPersistAnyField()throws Exception{
        try(var f=new Fixture()){
            var before=f.settings.credentials();
            assertThrows(IllegalArgumentException.class,()->f.save(new SettingsUpdate(1001,"",new ProxyInput("HTTP","",8080,"",""))));
            assertEquals(before,f.settings.credentials());verifyNoInteractions(f.client);
        }
    }

    @Test void aTimedOutQueuedHttpSaveCannotApplyAfterTheCommandLaneBecomesAvailable()throws Exception{
        try(var f=new Fixture()){
            var before=f.settings.credentials();var entered=new CountDownLatch(1);var release=new CountDownLatch(1);
            var blocker=f.commands.submit(()->{entered.countDown();try{release.await(3,TimeUnit.SECONDS);}catch(InterruptedException interrupted){Thread.currentThread().interrupt();}});
            assertTrue(entered.await(3,TimeUnit.SECONDS));
            var mvc=org.springframework.test.web.servlet.setup.MockMvcBuilders.standaloneSetup(f.controller).setControllerAdvice(new io.github.telegramenhance.api.ApiErrors()).build();
            String json="{\"apiId\":1001,\"apiHash\":\"\",\"proxy\":{\"type\":\"HTTP\",\"host\":\"127.0.0.1\",\"port\":8080,\"username\":\"\",\"password\":\"\"}}";
            var request=mvc.perform(org.springframework.test.web.servlet.request.MockMvcRequestBuilders.put("/api/settings").contentType("application/json").content(json)).andReturn();
            var context=(org.springframework.mock.web.MockAsyncContext)request.getRequest().getAsyncContext();
            for(var listener:context.getListeners())listener.onTimeout(new jakarta.servlet.AsyncEvent(context));
            release.countDown();blocker.get(3,TimeUnit.SECONDS);f.commands.submit(()->{}).get(3,TimeUnit.SECONDS);
            assertEquals(before,f.settings.credentials());verifyNoInteractions(f.client);
        }
    }

    private static ProxyInput proxyInput(){return new ProxyInput("HTTP","127.0.0.1",8080,"new-user","new-password");}
    private static Object result(Object response){
        if(response instanceof CompletableFuture<?> pending)response=pending.join();
        if(response instanceof org.springframework.web.context.request.async.DeferredResult<?> deferred){
            long deadline=System.nanoTime()+TimeUnit.SECONDS.toNanos(3);
            while(!deferred.hasResult()&&System.nanoTime()<deadline)try{Thread.sleep(5);}catch(InterruptedException failure){Thread.currentThread().interrupt();throw new AssertionError(failure);}
            assertTrue(deferred.hasResult());response=deferred.getResult();
        }
        if(response instanceof CompletionException failure){if(failure.getCause() instanceof RuntimeException cause)throw cause;throw failure;}
        if(response instanceof RuntimeException failure)throw failure;
        return response;
    }

    private final class Fixture implements AutoCloseable{
        final AppPaths paths=new AppPaths(directory);final Database database=new Database(paths);
        final SettingsService settings=new SettingsService(database,new SecretProtector());
        final TelegramService service=mock(TelegramService.class,CALLS_REAL_METHODS);
        final TelegramClient client=mock(TelegramClient.class);
        final ExecutorService commands=Executors.newSingleThreadExecutor();
        final Map<String,Object> systemValues=new ConcurrentHashMap<>();
        final WorkbenchController controller;
        Fixture()throws Exception{
            settings.save(new SettingsUpdate(1001,HASH,new ProxyInput("SOCKS5","127.0.0.1",1080,"old-user","old-password")));
            set(service,"settings",settings);set(service,"paths",paths);set(service,"systemProxy",new SystemProxyResolver(()->systemValues));
            set(service,"commands",commands);set(service,"sessionLock",new Object());set(service,"client",client);set(service,"clientGeneration",1L);
            set(service,"userId","1");set(service,"connecting",true);set(service,"parametersConfigured",true);set(service,"authState","READY");
            set(service,"connectionState","READY");set(service,"closed",new CompletableFuture<>());set(service,"connection",settings.credentials());
            set(service,"codeDelivery",new AuthCodeDelivery());
            when(client.sendAsync(any(TdApi.TestProxy.class))).thenReturn(CompletableFuture.completedFuture(new TdApi.Ok()));
            when(client.sendAsync(any(TdApi.AddProxy.class))).thenReturn(CompletableFuture.completedFuture(new TdApi.AddedProxy()));
            when(client.sendAsync(any(TdApi.DisableProxy.class))).thenReturn(CompletableFuture.completedFuture(new TdApi.Ok()));
            controller=new WorkbenchController(settings,service,database,paths,null);
        }
        SettingsUpdate update(String hash){return new SettingsUpdate(1001,hash,new ProxyInput("HTTP","127.0.0.1",8080,"new-user","new-password"));}
        SettingsView save(SettingsUpdate input){
            return (SettingsView)result(controller.save(input));
        }
        public void close(){commands.shutdownNow();database.close();}
    }
    private static void set(Object instance,String name,Object value)throws Exception{
        Field field=instance.getClass().getDeclaredField(name);field.setAccessible(true);field.set(instance,value);
    }
}
