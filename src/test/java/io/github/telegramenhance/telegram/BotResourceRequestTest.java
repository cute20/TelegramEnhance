package io.github.telegramenhance.telegram;

import static org.junit.jupiter.api.Assertions.*;
import io.github.telegramenhance.telegram.BotReader.Target;
import it.tdlight.jni.TdApi;
import java.util.*;
import java.util.concurrent.*;
import org.junit.jupiter.api.Test;

class BotResourceRequestTest {
    @Test void openingAnOriginalResourceLinkKeepsTheBotIdentityWithoutSendingAnything(){
        for(String link:List.of("https://t.me/sample_bot?start=private-resource","tg://resolve?domain=sample_bot&start=private-resource","HTTPS://T.ME/sample_bot?start=private-resource")){
            var f=new Fixture();assertEquals(f.target.chatId(),f.reader.open(link,1).chatId());
            assertEquals(0,f.sent());assertEquals("/start private-resource",f.reader.normalizeRecoveryRequest(f.target,link,1));
        }
    }
    @Test void originalResourceLinksRetainTheirStartParameterWhenReplayed(){
        for(String link:List.of("https://t.me/sample_bot?start=private-resource","tg://resolve?domain=sample_bot&start=private-resource","HTTPS://T.ME/sample_bot?start=private-resource")){
            var f=new Fixture();f.reader.sendResourceRequest(f.target,link,1,()->{});
            var sent=(TdApi.SendMessage)f.calls.stream().filter(TdApi.SendMessage.class::isInstance).findFirst().orElseThrow();
            assertEquals("/start private-resource",((TdApi.InputMessageText)sent.inputMessageContent).text.text);
        }
    }
    @Test void aResourceLinkForAnotherBotCannotSendAnything(){
        for(String link:List.of("https://t.me/another_bot?start=private-resource","https://T.ME/another_bot?start=private-resource","HTTPS://t.me/another_bot?start=private-resource")){
            var f=new Fixture();f.publicChatId=99;
            assertThrows(IllegalArgumentException.class,()->f.reader.sendResourceRequest(f.target,link,1,()->{}));assertEquals(0,f.sent());
        }
    }
    @Test void malformedOrAmbiguousResourceLinksCannotDispatchARequest(){
        for(String link:List.of("https://t.me/sample_bot?start=one&start=two","https://t.me/sample_bot?startgroup=resource","https://t.me/sample_bot?start=","https://t.me/sample_bot?start=resource#fragment","tg://resolve?domain=sample_bot&domain=other_bot&start=resource","http://t.me/sample_bot?start=resource","https://example.com/sample_bot?start=resource")){
            var f=new Fixture();assertThrows(IllegalArgumentException.class,()->f.reader.sendResourceRequest(f.target,link,1,()->{}));assertEquals(0,f.sent(),link);
        }
    }
    @Test void aBareStartCommandIsNotAReproducibleResourceRequest(){
        for(String text:List.of("/start"," /start ","/start@sample_bot")){
            var f=new Fixture();f.message.content=new TdApi.MessageText(new TdApi.FormattedText(text,new TdApi.TextEntity[0]),null,null);
            assertNull(f.reader.captureRequest(f.target,"100",1));assertEquals(0,f.sent());
        }
    }
    @Test void capturesOnlyTheConfirmedOutgoingRequestInTheOriginalPrivateBot(){
        var f=new Fixture();assertEquals("/start private-resource",f.reader.captureRequest(f.target,"100",1));
        for(String change:List.of("incoming","sender","pending","chat","identity")){
            f=new Fixture();switch(change){case "incoming"->f.message.isOutgoing=false;case "sender"->f.message.senderId=new TdApi.MessageSenderUser(2);case "pending"->f.message.sendingState=new TdApi.MessageSendingStatePending();case "chat"->f.message.chatId=99;case "identity"->f.message.id=101;}
            assertNull(f.reader.captureRequest(f.target,"100",1),change);assertEquals(0,f.sent());
        }
    }
    @Test void sendsOnlyToTheVerifiedBotAndChecksStopAgainImmediatelyBeforeTheMutation(){
        var f=new Fixture();f.reader.sendResourceRequest(f.target,"/start private-resource",1,()->{});
        assertEquals(1,f.sent());var request=(TdApi.SendMessage)f.calls.stream().filter(TdApi.SendMessage.class::isInstance).findFirst().orElseThrow();
        assertEquals(71,request.chatId);assertEquals("/start private-resource",((TdApi.InputMessageText)request.inputMessageContent).text.text);assertEquals(0,request.options.paidMessageStarCount);
        f=new Fixture();f.stop=true;var stopped=f;var problem=assertThrows(BotReader.OperationNotInvoked.class,()->stopped.reader.sendResourceRequest(stopped.target,"/start private-resource",1,()->{if(stopped.stop)throw new IllegalStateException("stopped");}));assertInstanceOf(IllegalStateException.class,problem.getCause());assertEquals(0,f.sent());
    }
    @Test void aNonBotOrChangedSessionCannotReceiveAReplay(){
        var f=new Fixture();f.user.type=new TdApi.UserTypeRegular();assertThrows(IllegalArgumentException.class,()->f.reader.sendResourceRequest(f.target,"x",1,()->{}));assertEquals(0,f.sent());
    }
    @Test void reconcilesTheConfirmedOutgoingMessageAfterTheBarrierWithoutSendingAgain(){
        var f=new Fixture();assertEquals("100",f.reader.confirmResourceRequest(f.target,"/start private-resource","99",1));
        assertNull(f.reader.confirmResourceRequest(f.target,"/start private-resource","100",1));assertEquals(0,f.sent());
        f.history=new TdApi.Message[]{f.message,f.message};assertThrows(IllegalArgumentException.class,()->f.reader.confirmResourceRequest(f.target,"/start private-resource","99",1));
    }
    @Test void aRequestBehindMoreThanFiftyRepliesIsStillReconciled(){
        var f=new Fixture();f.history=java.util.stream.LongStream.rangeClosed(151,200).mapToObj(id->{var m=new TdApi.Message();m.id=id;m.chatId=71;m.senderId=new TdApi.MessageSenderUser(72);return m;}).toArray(TdApi.Message[]::new);
        f.older=new TdApi.Message[]{f.message};assertEquals("100",f.reader.confirmResourceRequest(f.target,"/start private-resource","99",1));
    }
    @Test void aShortNativeHistoryPageDoesNotHideTheSavedRequestOnTheNextPage(){
        var f=new Fixture();f.history=java.util.stream.LongStream.rangeClosed(151,160).mapToObj(id->{var m=new TdApi.Message();m.id=id;m.chatId=71;m.senderId=new TdApi.MessageSenderUser(72);return m;}).toArray(TdApi.Message[]::new);
        f.older=new TdApi.Message[]{f.message};assertEquals("100",f.reader.confirmResourceRequest(f.target,"/start private-resource","99",1));
    }
    @Test void aNewerDifferentRequestHiddenBehindManyRepliesCannotAuthorizePaging(){
        var f=new Fixture();f.history=java.util.stream.LongStream.rangeClosed(151,200).mapToObj(id->{var m=new TdApi.Message();m.id=id;m.chatId=71;m.senderId=new TdApi.MessageSenderUser(72);return m;}).toArray(TdApi.Message[]::new);
        var other=new TdApi.Message();other.id=150;other.chatId=71;other.isOutgoing=true;other.senderId=new TdApi.MessageSenderUser(1);f.older=new TdApi.Message[]{other};
        assertThrows(IllegalArgumentException.class,()->f.reader.validateRecoveryBoundary(f.target,"100",1));assertEquals(0,f.sent());
    }
    @Test void aDeletedOriginalCommandCanStillHaveAVerifiedReplyBoundary(){
        var f=new Fixture();var reply=new TdApi.Message();reply.id=151;reply.chatId=71;reply.senderId=new TdApi.MessageSenderUser(72);f.history=new TdApi.Message[]{reply};
        var old=new TdApi.Message();old.id=99;old.chatId=71;old.senderId=new TdApi.MessageSenderUser(72);f.older=new TdApi.Message[]{old};
        assertDoesNotThrow(()->f.reader.validateRecoveryBoundary(f.target,"100",1));assertEquals(0,f.sent());
    }
    @Test void aFailedNativeReceiptRetainsItsOneHourMinimumRetryDelay(){
        var f=new Fixture();f.observe=true;f.message.sendingState=new TdApi.MessageSendingStatePending();f.failReceipt=true;
        var error=assertThrows(BotReader.RetryableRefusal.class,()->f.reader.sendResourceRequest(f.target,"/start private-resource",1,()->{}));assertEquals(3_600_000,error.minimumDelayMillis());
    }
    @Test void aMetadataFailureBeforeSendingIsAProvenRefusalInsteadOfAnUnknownSend(){
        var f=new Fixture();f.failChatRead=true;
        assertThrows(BotReader.RetryableRefusal.class,()->f.reader.sendResourceRequest(f.target,"/start private-resource",1,()->{}));assertEquals(0,f.sent());
    }
    @Test void aMetadataFailureBeforeTheCallbackAllowsARetryWithoutDispatchingAnything(){
        var f=new Fixture();f.failChatRead=true;
        assertThrows(BotReader.RetryableRefusal.class,()->f.reader.press(f.target,"100",new BotReader.Button(0,0,"next","CALLBACK",new byte[]{1}),1,()->{},"99"));
        assertTrue(f.calls.stream().noneMatch(TdApi.GetCallbackQueryAnswer.class::isInstance));
    }
    @Test void anExpiredPreDispatchBudgetIsProvenNotInvoked(){
        var f=new Fixture();var checks=new java.util.concurrent.atomic.AtomicInteger();
        assertThrows(BotReader.OperationNotInvoked.class,()->f.reader.sendResourceRequest(f.target,"/start private-resource",1,()->{if(checks.incrementAndGet()==2)f.clock.set(TimeUnit.SECONDS.toNanos(46));}));assertEquals(0,f.sent());
    }
    @Test void stoppingWhileNativeDispatchIsQueuedStillPreventsTheMutation(){
        var f=new Fixture();f.stopAtDispatch=true;
        assertThrows(BotReader.OperationNotInvoked.class,()->f.reader.sendResourceRequest(f.target,"/start private-resource",1,()->{if(f.stop)throw new IllegalStateException("stopped");}));assertEquals(0,f.sent());
    }
    @Test void nativeSendReceiptConfirmsARequestEvenIfTheBotImmediatelyDeletesItsChatMessage(){
        var f=new Fixture();f.observe=true;f.message.sendingState=new TdApi.MessageSendingStatePending();
        assertEquals("201",f.reader.sendResourceRequest(f.target,"/start private-resource",1,()->{}));
        assertEquals(0,f.calls.stream().filter(TdApi.GetChatHistory.class::isInstance).count());
    }
    private static final class Fixture implements BotReader.Gateway{
        final Target target=new Target("71","72","bot");final TdApi.Chat chat=new TdApi.Chat();final TdApi.User user=new TdApi.User();final TdApi.Message message=new TdApi.Message();
        final List<TdApi.Function<?>> calls=new ArrayList<>();TdApi.Message[] history,older;boolean stop,observe,failReceipt,failChatRead,stopAtDispatch;long publicChatId=71;java.util.function.Consumer<TdApi.Update> listener;
        final java.util.concurrent.atomic.AtomicLong clock=new java.util.concurrent.atomic.AtomicLong();final BotReader reader=new BotReader(this,()->"1",()->1L,clock::get);
        Fixture(){chat.id=71;chat.type=new TdApi.ChatTypePrivate(72);user.id=72;user.type=new TdApi.UserTypeBot();message.id=100;message.chatId=71;message.isOutgoing=true;message.senderId=new TdApi.MessageSenderUser(1);message.content=new TdApi.MessageText(new TdApi.FormattedText("/start private-resource",new TdApi.TextEntity[0]),null,null);history=new TdApi.Message[]{message};}
        long sent(){return calls.stream().filter(TdApi.SendMessage.class::isInstance).count();}
        public AutoCloseable observe(long generation,java.util.function.Consumer<TdApi.Update> listener){this.listener=listener;return observe?()->{this.listener=null;}:null;}
        public <R extends TdApi.Object>CompletableFuture<R>dispatch(long generation,TdApi.Function<R> request,Runnable beforeNative){if(stopAtDispatch)stop=true;beforeNative.run();return read(generation,request);}
        @SuppressWarnings("unchecked")public <R extends TdApi.Object>CompletableFuture<R>read(long generation,TdApi.Function<R> request){calls.add(request);TdApi.Object result;
            if(request instanceof TdApi.GetChat&&failChatRead)return CompletableFuture.failedFuture(new RuntimeException("timeout"));
            if(request instanceof TdApi.SearchPublicChat){var found=new TdApi.Chat();found.id=publicChatId;found.type=chat.type;result=found;}
            else if(request instanceof TdApi.GetChat)result=chat;else if(request instanceof TdApi.GetUser)result=user;else if(request instanceof TdApi.GetMessage||request instanceof TdApi.SendMessage)result=message;
            else if(request instanceof TdApi.GetChatHistory get){var rows=get.fromMessageId>0&&older!=null?older:history;result=new TdApi.Messages(rows.length,rows);}else throw new AssertionError(request.getClass().getSimpleName());
            if(request instanceof TdApi.SendMessage&&observe){var finalMessage=new TdApi.Message();finalMessage.id=201;finalMessage.chatId=71;finalMessage.isOutgoing=true;finalMessage.senderId=new TdApi.MessageSenderUser(1);finalMessage.content=message.content;
                if(failReceipt){var failed=new TdApi.MessageSendingStateFailed();failed.retryAfter=3600;failed.error=new TdApi.Error(429,"FLOOD_WAIT_3600");finalMessage.sendingState=failed;listener.accept(new TdApi.UpdateMessageSendFailed(finalMessage,100,failed.error));}
                else listener.accept(new TdApi.UpdateMessageSendSucceeded(finalMessage,100));}
            return CompletableFuture.completedFuture((R)result);
        }
    }
}
